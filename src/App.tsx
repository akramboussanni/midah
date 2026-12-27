import { useState, useEffect } from 'react';
import { Search, Plus, StopCircle, X, Mic, ListMusic, Headphones, Keyboard, SlidersHorizontal } from 'lucide-react';
import { TabType, Hotkey } from './types';
import { useAudio } from './hooks/useAudio';
import { useSounds } from './hooks/useSounds';
import { useHotkeys } from './hooks/useHotkeys';
import { useHotkeyStatus } from './hooks/useHotkeyStatus';
import { useSoundsMuted } from './hooks/useSoundsMuted';
import { useViewPreference } from './hooks/useViewPreference';
import { Header } from './components/Header';
import { Navigation } from './components/Navigation';
import { SoundCard } from './components/SoundCard';
import { SoundListItem } from './components/SoundListItem';
import { ViewToggle } from './components/ViewToggle';
import { CategorySidebar } from './components/CategorySidebar';
import { YouTubeSearch } from './components/YouTubeSearch';
import { invoke } from '@tauri-apps/api/core';
import { DependencyProvider } from './contexts/DependencyContext';
import { HotkeyInput } from './components/HotkeyInput';
import { Group, Row, Switch, VolumeRow } from './components/Settings';
import { listen } from '@tauri-apps/api/event';
import { PlayingDrawer } from './components/PlayingDrawer';
import { VoiceIsolation } from './components/VoiceIsolation';
import { MicSettings } from './components/MicSettings';
import { Select } from './components/Select';



function App() {
  const [searchQuery, setSearchQuery] = useState('');
  const [activeTab, setActiveTab] = useState<TabType>('sounds');
  const [selectedCategory, setSelectedCategory] = useState('All');

  const [closeToTray, setCloseToTray] = useState(false);
  const [trayBusy, setTrayBusy] = useState(true);
  const [trayError, setTrayError] = useState('');
  const [concurrentAudio, setConcurrentAudio] = useState(true);
  const [dbCategories, setDbCategories] = useState<string[]>([]);
  const [settingsTab, setSettingsTab] = useState<'general' | 'devices' | 'hotkeys'>('general');
  const [showHelpDialog, setShowHelpDialog] = useState(false);
  const [isPlayingDrawerOpen, setIsPlayingDrawerOpen] = useState(false);
  const [ytDlpUpdate, setYtDlpUpdate] = useState<{ busy: boolean; error?: boolean; text?: string }>({ busy: false });
  const { muted: soundsMuted, error: unmuteError, unmute: unmuteSounds } = useSoundsMuted();
  const { view: currentView, updateView: setCurrentView, isLoading: viewLoading } = useViewPreference();

  const {
    getOutputDevices,
    selectedOutputDevice,
    virtualVolume,
    outputVolume,
    playingSounds,
    pausedSounds,
    setSoundPaused,
    localOnlySounds,
    handlePlaySound,
    handleStopSound,
    handleStopAllSounds,
    handleSeekSound,
    getPlaybackPosition,
    handleVirtualVolumeChange,
    handleOutputVolumeChange,
    handleOutputDeviceChange,
    debugAudioStatus,
    micStatus,
    micBusy,
    micError,
    loadMicStatus,
    enableMic,
    disableMic,
  } = useAudio();

  const {
    sounds: rawSounds,
    isLoading,
    loadSounds,
    handleImportAudio,
    handleSoundVolumeChange,
    handleRemoveSound,

    handleSetStartPosition,
    handleSetHotkey,
    handleSetCategories,
  } = useSounds();

  const handleSetDisplayName = async (soundId: string, displayName: string | null) => {
    try {
      await invoke('update_sound_display_name', { id: soundId, displayName });
      await loadSounds();
    } catch (error) {
      console.error('Failed to update display name:', error);
    }
  };
  const { status: hotkeyStatus, shown: shownHotkey, note: hotkeyNote } = useHotkeyStatus();
  const sounds = rawSounds.map(normalizeSoundHotkey);

  const {
    loading: hotkeysLoading,
    error: hotkeysError,
    hotkeyBindings,
    reloadBindings: reloadHotkeyBindings,
  } = useHotkeys();

  const filteredSounds = sounds.filter(sound => {
    const searchText = searchQuery.toLowerCase();
    const matchesSearch = sound.name.toLowerCase().includes(searchText) || 
                         (sound.display_name && sound.display_name.toLowerCase().includes(searchText));
    const categoriesList = sound.categories && sound.categories.length > 0
      ? sound.categories
      : (sound.category ? [sound.category] : []);
    const normalizedList = categoriesList.length > 0 ? categoriesList : ['Uncategorized'];
    const matchesCategory = selectedCategory === 'All' || normalizedList.includes(selectedCategory);
    return matchesSearch && matchesCategory;
  });

  const categorySet = new Set<string>(dbCategories);
  for (const s of sounds) {
    const list = s.categories && s.categories.length > 0 ? s.categories : (s.category ? [s.category] : []);
    if (list.length === 0) categorySet.add('Uncategorized');
    for (const c of list) categorySet.add(c || 'Uncategorized');
  }
  const categories = Array.from(categorySet).sort();
  const soundCounts = categories.reduce((acc, category) => {
    acc[category] = sounds.filter(s => {
      const list = s.categories && s.categories.length > 0 ? s.categories : (s.category ? [s.category] : []);
      const normalized = list.length > 0 ? list : ['Uncategorized'];
      return normalized.includes(category);
    }).length;
    return acc;
  }, {} as Record<string, number>);
  soundCounts['All'] = sounds.length;

  (window as any).debugAudioStatus = debugAudioStatus;

  const openDevices = () => {
    setShowHelpDialog(false);
    setActiveTab('settings');
    setSettingsTab('devices');
    loadMicStatus();
  };

  const handleTabChange = (tab: TabType) => {
    setActiveTab(tab);
    if (tab === 'settings') {
      setSettingsTab('general');
      loadMicStatus();
    }
  };

  useEffect(() => {
    invoke<boolean>('close_to_tray_enabled').then(setCloseToTray)
      .catch(e => setTrayError(String(e))).finally(() => setTrayBusy(false));
    loadConcurrentAudioSetting();
    loadCategories();
  }, []);

  const loadCategories = async () => {
    try {
      const cats = await invoke<any[]>('get_categories');
      const names = Array.isArray(cats) ? cats.map((c: any) => c?.name).filter(Boolean) : [];
      setDbCategories(Array.from(new Set(names)));
    } catch (error) {
      console.error('Failed to load categories:', error);
    }
  };

  const loadConcurrentAudioSetting = async () => {
    try {
      const setting = await invoke<string | null>('get_setting', { key: 'concurrent_audio' });
      if (setting !== null) {
        setConcurrentAudio(setting === 'true');
      }
    } catch (error) {
      console.error('Failed to load concurrent audio setting:', error);
    }
  };

  const saveConcurrentAudioSetting = async (value: boolean) => {
    try {
      await invoke('save_setting', { key: 'concurrent_audio', value: value.toString() });
    } catch (error) {
      console.error('Failed to save concurrent audio setting:', error);
    }
  };

  const handleConcurrentAudioChange = (value: boolean) => {
    setConcurrentAudio(value);
    saveConcurrentAudioSetting(value);
  };

  useEffect(() => {
    const unlistenPromise = listen<string>('play_sound_by_id', (event) => {
      const soundId = event.payload;
      if (soundId && handlePlaySound) {
        handlePlaySound(soundId, false, true);
      }
    });
    return () => {
      unlistenPromise.then((unlisten) => unlisten());
    };
  }, [handlePlaySound]);

  useEffect(() => {
    console.log('[debug] Sounds:', sounds.map(s => ({ id: s.id, name: s.name, hotkey: s.hotkey })));
  }, [sounds]);



  function normalizeSoundHotkey(sound: any): any {
    return {
      ...sound,
      startPosition: sound.startPosition ?? sound.start_position,
      hotkey: shownHotkey(`sound_${sound.id}`, typeof sound.hotkey === 'string' ? undefined : sound.hotkey ?? undefined)
    };
  }

  if (isLoading) {
    return (
      <div className="min-h-screen bg-page flex items-center justify-center">
        <div className="text-center space-y-4">
          <div className="loading-dots">
            <div></div>
            <div></div>
            <div></div>
          </div>
          <p className="text-dim text-sm">Initializing soundboard...</p>
        </div>
      </div>
    );
  }

  const playbackActions = [
    ['global_stop', 'Stop all sounds'],
    ['global_pause_last', 'Pause last played sound'],
    ['global_resume_last', 'Resume last paused sound'],
    ['global_stop_last', 'Stop last played sound'],
  ] as const;

  function parseHotkeyString(hotkey: string): Hotkey {
    const parts = hotkey.split('+');
    const mods = { ctrl: false, alt: false, shift: false, meta: false };
    let key = '';
    for (const part of parts) {
      const p = part.toLowerCase();
      if (p === 'ctrl') mods.ctrl = true;
      else if (p === 'alt') mods.alt = true;
      else if (p === 'shift') mods.shift = true;
      else if (p === 'meta' || p === 'cmd' || p === 'win') mods.meta = true;
      else key = part;
    }
    return { key, modifiers: mods };
  }

  return (
    <DependencyProvider>
      <div className="h-screen flex flex-col overflow-hidden bg-page">
        <Header
          virtualVolume={virtualVolume}
          outputVolume={outputVolume}
          onVirtualVolumeChange={handleVirtualVolumeChange}
          onOutputVolumeChange={handleOutputVolumeChange}
          micStatus={micStatus}
          micBusy={micBusy}
        >
          <Navigation activeTab={activeTab} onTabChange={handleTabChange} />
        </Header>

        {activeTab === 'sounds' && micStatus?.platform === 'windows' && !micStatus.active && (
          <div className="flex shrink-0 items-center gap-3 border-b border-line bg-raised px-6 py-3">
            <Mic className="h-5 w-5 shrink-0 text-dim" />
            <div className="flex-1" role="status">
              <p className="text-sm font-medium">Only you can hear your sounds</p>
              <p className="text-xs text-dim">Set up your microphone to share sounds in calls and games.</p>
            </div>
            <button className="btn btn-light shrink-0" onClick={openDevices}>Set up microphone</button>
          </div>
        )}

        {soundsMuted && (
          <div role="alert" className="flex flex-shrink-0 items-center justify-between gap-6 bg-control px-6 py-3">
            <div className="min-w-0 text-sm">
              <p className="text-danger-text">Nobody can hear your sounds: Midah is muted in your system's volume mixer.</p>
              {unmuteError && <p className="mt-1 break-words text-xs text-dim">{unmuteError}</p>}
            </div>
            <button onClick={unmuteSounds} className="btn btn-light flex-shrink-0">Unmute</button>
          </div>
        )}

        <main className="flex flex-1 min-h-0 overflow-y-auto">
          {activeTab === 'sounds' && (
            <div className="flex w-full">
              <CategorySidebar
                categories={categories}
                selectedCategory={selectedCategory}
                onCategorySelect={setSelectedCategory}
                soundCounts={soundCounts}
                onCreateCategory={async (categoryName) => {
                  try {
                    await invoke('add_category', { name: categoryName, color: null });
                    await loadCategories();
                    setSelectedCategory(categoryName);
                  } catch (e) {
                    console.error('Failed to add category', e);
                  }
                }}
                onDeleteCategory={async (categoryName) => {
                  try {
                    await invoke('remove_category', { id: categoryName });
                    if (selectedCategory === categoryName) {
                      setSelectedCategory('All');
                    }
                    await loadCategories();
                    await loadSounds();
                  } catch (e) {
                    console.error('Failed to remove category', e);
                  }
                }}
              />
              <div className="flex-1 overflow-y-auto">
                <div className="container mx-auto px-6 py-8">
                  <div className="space-y-8 fade-in">
                    <div>
                <div className="flex items-center justify-between mb-6">
                  <div className="flex items-center space-x-4 flex-1 max-w-md">
                    <div className="relative flex-1">
                      <Search className="absolute left-3 top-1/2 -translate-y-1/2 h-4 w-4 text-dim pointer-events-none z-10" />
                      <input
                        type="text"
                        placeholder="Search sounds..."
                        value={searchQuery}
                        onChange={(e) => setSearchQuery(e.target.value)}
                        className="field w-full pl-9 pr-9"
                      />
                      {searchQuery && (
                        <button
                          onClick={() => setSearchQuery('')}
                          className="absolute right-3 top-1/2 -translate-y-1/2 text-dim hover:text-fg transition-colors duration-200 z-10"
                          title="Clear search"
                        >
                          <X className="h-4 w-4" />
                        </button>
                      )}
                    </div>
                  </div>
                  <div className="flex items-center gap-2">
                    {micStatus && micStatus.platform !== 'windows' && !micStatus.active && (
                      <button
                        onClick={() => setShowHelpDialog(true)}
                        className="text-sm text-dim hover:text-fg mr-3"
                      >Nobody can hear me!</button>
                    )}
                    <ViewToggle view={currentView} onViewChange={setCurrentView} isLoading={viewLoading} />
                    <div className="relative group">
                      <button
                        onClick={handleImportAudio}
                        className="bg-control hover:bg-control-hover text-fg p-2 rounded-lg transition-colors duration-200"
                        title="Import audio"
                      >
                        <Plus className="h-5 w-5" />
                      </button>
                      <div className="absolute bottom-full left-1/2 transform -translate-x-1/2 mb-2 px-2 py-1 bg-control text-fg text-xs rounded opacity-0 group-hover:opacity-100 transition-opacity duration-200 whitespace-nowrap z-10 pointer-events-none">
                        Import audio
                      </div>
                    </div>
                    <button
                      onClick={() => setIsPlayingDrawerOpen(true)}
                      className="bg-control hover:bg-control-hover text-fg p-2 rounded-lg transition-colors duration-200"
                      title="Show playing"
                    >
                      <ListMusic className="h-5 w-5" />
                    </button>
                    <button
                      onClick={handleStopAllSounds}
                      className="bg-danger hover:bg-danger-hover text-fg p-2 rounded-lg transition-colors duration-200"
                      title="Stop all sounds"
                    >
                      <StopCircle className="h-5 w-5" />
                    </button>
                  </div>
                </div>


                {currentView === 'grid' ? (
                  <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4 gap-4 items-start">
                    {filteredSounds.map((sound, index) => (
                      <SoundCard
                        key={sound.id}
                        sound={sound}
                        isPlaying={playingSounds.has(sound.id) && !pausedSounds.has(sound.id)}
                        pausedAt={pausedSounds.get(sound.id)}
                        onPauseChange={setSoundPaused}
                        isPlayingLocalOnly={localOnlySounds.has(sound.id)}
                        onPlay={(soundId) => handlePlaySound(soundId, false, concurrentAudio)}
                        onStop={handleStopSound}
                        onVolumeChange={handleSoundVolumeChange}
                        onRemove={async (id, del) => { console.log('[App] onRemove forwarded', { id, del }); await handleRemoveSound(id, del); console.log('[App] onRemove completed', { id, del }); }}
                        onPlayLocal={(soundId) => handlePlaySound(soundId, true, concurrentAudio)}
                        onSetStartPosition={handleSetStartPosition}
                        onSetHotkey={(soundId, hotkey) => {
                          if (typeof hotkey === 'string') return;
                          handleSetHotkey(soundId, hotkey);
                        }}
                        onSetCategories={handleSetCategories}
                        onSetDisplayName={handleSetDisplayName}
                        availableCategories={categories}
                        onSeek={handleSeekSound}
                        getPlaybackPosition={getPlaybackPosition}
                        index={index}
                      />
                    ))}
                  </div>
                ) : (
                  <div className={filteredSounds.length ? 'divide-y divide-line rounded-lg border border-line bg-sunken' : ''}>
                    {filteredSounds.map((sound) => (
                      <SoundListItem
                        key={sound.id}
                        sound={sound}
                        isPlaying={playingSounds.has(sound.id) && !pausedSounds.has(sound.id)}
                        pausedAt={pausedSounds.get(sound.id)}
                        onPauseChange={setSoundPaused}
                        isPlayingLocalOnly={localOnlySounds.has(sound.id)}
                        onPlay={(soundId) => handlePlaySound(soundId, false, concurrentAudio)}
                        onStop={handleStopSound}
                        onVolumeChange={handleSoundVolumeChange}
                        onRemove={async (id, del) => { console.log('[App] onRemove forwarded', { id, del }); await handleRemoveSound(id, del); console.log('[App] onRemove completed', { id, del }); }}
                        onPlayLocal={(soundId) => handlePlaySound(soundId, true, concurrentAudio)}
                        onSetStartPosition={handleSetStartPosition}
                        onSetHotkey={(soundId, hotkey) => {
                          if (typeof hotkey === 'string') return;
                          handleSetHotkey(soundId, hotkey);
                        }}
                        onSetCategories={handleSetCategories}
                        onSetDisplayName={handleSetDisplayName}
                        availableCategories={categories}
                        onSeek={handleSeekSound}
                        getPlaybackPosition={getPlaybackPosition}
                      />
                    ))}
                  </div>
                )}

              {filteredSounds.length === 0 && (
                <div className="text-center py-16">
                  <p className="text-sm text-fg">{sounds.length === 0 ? 'No sounds yet' : 'No sounds match'}</p>
                  {sounds.length === 0 && (
                    <p className="mt-1 text-sm text-dim">Import an audio file, or add one from YouTube.</p>
                  )}
                </div>
              )}
                    </div>
                  </div>
                </div>
              </div>
            </div>
          )}

          {activeTab === 'youtube' && (
            <div className="w-full max-w-7xl self-start px-6 pt-6 pb-12">
              <div>
                <YouTubeSearch onSoundAdded={loadSounds} />
              </div>
            </div>
          )}

          {showHelpDialog && (
            <div className="fixed inset-0 z-50 flex items-center justify-center">
              <div className="absolute inset-0 bg-black/60" onClick={() => setShowHelpDialog(false)}></div>
              <div className="popup relative max-w-lg w-full mx-4 p-6 space-y-4">
                <div className="flex items-center justify-between">
                  <h3 className="text-base font-medium">Play sounds through your mic</h3>
                  <button onClick={() => setShowHelpDialog(false)} className="text-dim hover:text-fg">
                    <X className="h-5 w-5" />
                  </button>
                </div>
                <p className="text-sm text-fg">Sounds aren't reaching a microphone yet.</p>
                <ol className="list-decimal list-inside text-sm text-fg space-y-1">
                  <li>Go to Settings → Devices.</li>
                  <li>Under Microphone, pick the mic you talk into.</li>
                  <li>Press the button below it.</li>
                </ol>
                <div className="flex items-center justify-end gap-2 pt-2">
                  <button
                    onClick={() => setShowHelpDialog(false)}
                    className="btn"
                  >Close</button>
                  <button
                    onClick={openDevices}
                    className="btn btn-light"
                  >Open Devices</button>
                </div>
              </div>
            </div>
          )}

          

          {activeTab === 'settings' && (
            <div className="flex w-full">
              <nav aria-label="Settings" className="w-64 flex-shrink-0 space-y-1 overflow-y-auto border-r border-line p-4">
                {([['general', 'General', SlidersHorizontal], ['devices', 'Devices', Headphones], ['hotkeys', 'Hotkeys', Keyboard]] as const).map(([id, label, Icon]) => (
                  <button
                    key={id}
                    aria-current={settingsTab === id ? 'page' : undefined}
                    onClick={() => {
                      setSettingsTab(id);
                      if (id === 'hotkeys') reloadHotkeyBindings();
                    }}
                    className={`flex w-full items-center gap-3 rounded-lg p-2 text-left text-sm ${settingsTab === id ? 'bg-control text-fg' : 'text-dim hover:text-fg'}`}
                  >
                    <Icon className="h-4 w-4" />
                    {label}
                  </button>
                ))}
              </nav>
              <div key={settingsTab} className="min-w-0 flex-1 overflow-y-auto">
                <div className="max-w-4xl space-y-6 px-6 pt-5 pb-12">
                  {settingsTab === 'devices' && (
                    <>
                      <Group title="Output">
                        <Row label="Play sounds on">
                          <Select
                            label="Play sounds on"
                            value={selectedOutputDevice}
                            options={getOutputDevices().map(d => ({ value: d.name, label: d.label }))}
                            onChange={handleOutputDeviceChange}
                          />
                        </Row>
                        <VolumeRow label="Volume" value={outputVolume} onChange={handleOutputVolumeChange} />
                      </Group>
                      <MicSettings
                        status={micStatus}
                        busy={micBusy}
                        error={micError}
                        micVolume={virtualVolume}
                        onMicVolumeChange={handleVirtualVolumeChange}
                        onEnable={enableMic}
                        onDisable={disableMic}
                      />
                    </>
                  )}
                  {settingsTab === 'hotkeys' && (
                    <>
                      {hotkeysError && <p role="alert" className="error-text">{hotkeysError}</p>}
                      {hotkeyStatus?.backend === 'portal' && (
                        <div className="flex items-center justify-between gap-6 text-sm">
                          {hotkeyStatus.error ? (
                            <p role="alert" className="error-text">Your desktop didn't accept the hotkeys: {hotkeyStatus.error}</p>
                          ) : hotkeyStatus.waiting ? (
                            <p role="status">Approve the new hotkeys in the window your desktop opened.</p>
                          ) : (
                            <p className="text-dim">Hotkeys work in every app and game. Approve each one once. {hotkeyStatus.canSet ? 'To change a key, click it and press the new one.' : hotkeyStatus.canConfigure ? 'To change a key, click it.' : "To change a key, use your desktop's shortcut settings."}</p>
                          )}
                        </div>
                      )}
                      {hotkeyStatus?.backend === 'x11' && (
                        <div className="text-sm">
                          <p className="text-danger-text">Hotkeys only work while an X11 app or game is focused.</p>
                          <p className="break-words text-xs text-dim">Your desktop doesn't offer global shortcuts to apps: {hotkeyStatus.error}</p>
                        </div>
                      )}
                      <Group title="Playback">
                        {playbackActions.map(([id, label]) => {
                          const raw = hotkeyBindings.find(binding => binding.id === id)?.hotkey;
                          const value = shownHotkey(id, raw ? parseHotkeyString(raw) : undefined);
                          const save = async (hotkey: Hotkey | null) => {
                            try {
                              await invoke('set_playback_hotkey', { id, hotkey });
                              await reloadHotkeyBindings();
                            } catch (error) {
                              window.alert(String(error));
                            }
                          };
                          return (
                            <Row key={id} label={label} hint={hotkeyNote(value)}>
                              <div className="w-80">
                                <HotkeyInput value={value} onChange={save} />
                              </div>
                              {(raw || value) && (
                                <button title="Clear hotkey" className="text-dim hover:text-fg" onClick={() => save(null)}>
                                  <X className="h-4 w-4" />
                                </button>
                              )}
                            </Row>
                          );
                        })}
                      </Group>
                      <Group title="Sounds">
                        {sounds.length === 0 && <Row label={hotkeysLoading ? 'Loading…' : 'No sounds yet'} />}
                        {sounds.map(sound => (
                          <Row key={sound.id} label={sound.display_name || sound.name} hint={hotkeyNote(sound.hotkey)}>
                            <div className="w-80">
                              <HotkeyInput
                                value={typeof sound.hotkey === 'string' ? undefined : sound.hotkey}
                                onChange={(hotkey: Hotkey) => handleSetHotkey(sound.id, hotkey)}
                              />
                            </div>
                            {sound.hotkey && (
                              <button title="Clear hotkey" className="text-dim hover:text-fg" onClick={() => handleSetHotkey(sound.id, undefined)}>
                                <X className="h-4 w-4" />
                              </button>
                            )}
                          </Row>
                        ))}
                      </Group>
                    </>
                  )}
                  {settingsTab === 'general' && (
                    <>
                      <VoiceIsolation settings micActive={!!micStatus?.active} busy={micBusy}
                        onUpdateEffect={micStatus?.platform === 'windows' ? () => {
                          const mic = micStatus.devices.find(d => d.enabled);
                          if (mic) enableMic(mic.id);
                        } : undefined} />
                      <Group title="Playback">
                        <Row label="Play several sounds at once" hint="When off, a new sound stops the one playing">
                          <Switch label="Play several sounds at once" checked={concurrentAudio} onChange={handleConcurrentAudioChange} />
                        </Row>
                      </Group>
                      <Group title="Window">
                        <Row label="Close to tray" hint="× hides Midah and keeps hotkeys active. Quit from the tray menu.">
                          <Switch label="Close to tray" checked={closeToTray} disabled={trayBusy}
                            onChange={async enabled => {
                              setTrayBusy(true);
                              setTrayError('');
                              try {
                                await invoke('set_close_to_tray', { enabled });
                                setCloseToTray(enabled);
                              } catch (e) {
                                setTrayError(String(e));
                              } finally {
                                setTrayBusy(false);
                              }
                            }} />
                        </Row>
                        {trayError && <p className="px-4 py-2 text-xs text-danger-text" role="alert">{trayError}</p>}
                      </Group>
                      <Group title="Troubleshooting">
                        <Row
                          label="YouTube downloader"
                          hint={ytDlpUpdate.text
                            ? <span role="status" className={ytDlpUpdate.error ? 'text-danger-text' : ''}>{ytDlpUpdate.text}</span>
                            : 'Update yt-dlp if downloads stop working'}
                        >
                          <button
                            disabled={ytDlpUpdate.busy}
                            className="btn"
                            onClick={async () => {
                              setYtDlpUpdate({ busy: true });
                              try {
                                await invoke('update_yt_dlp');
                                setYtDlpUpdate({ busy: false, text: 'yt-dlp is up to date' });
                              } catch (error) {
                                setYtDlpUpdate({ busy: false, error: true, text: String(error) });
                              }
                            }}
                          >
                            {ytDlpUpdate.busy ? 'Updating…' : 'Update'}
                          </button>
                        </Row>
                        <Row label="Debug" hint="Writes details to the log">
                          <button onClick={debugAudioStatus} className="btn">Audio status</button>
                          <button onClick={() => invoke('test_hotkey', { hotkey: 'Ctrl+1' }).catch(console.error)} className="btn">Test hotkey</button>
                        </Row>
                      </Group>
                    </>
                  )}
                </div>
              </div>
            </div>
          )}
        </main>
        {activeTab === 'sounds' && (
          <PlayingDrawer
            open={isPlayingDrawerOpen}
            onClose={() => setIsPlayingDrawerOpen(false)}
            soundsLookup={new Map(sounds.map(s => [s.id, s]))}
            playingIds={Array.from(new Set([...playingSounds, ...pausedSounds.keys()]))}
            pausedSounds={pausedSounds}
            onPauseChange={setSoundPaused}
            getPlaybackPosition={getPlaybackPosition}
            onSeek={handleSeekSound}
            onStop={handleStopSound}
            onVolumeChange={handleSoundVolumeChange}
            onStopAll={handleStopAllSounds}
          />
        )}
      </div>
    </DependencyProvider>
  );
}

export default App; 