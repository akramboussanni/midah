import { useState, useEffect } from 'react';
import { Search, Plus, StopCircle, X, ListMusic } from 'lucide-react';
import { TabType, Hotkey } from './types';
import { useAudio } from './hooks/useAudio';
import { useSounds } from './hooks/useSounds';
import { useHotkeys } from './hooks/useHotkeys';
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
import { HotkeySetting } from './components/HotkeySetting';
import { listen } from '@tauri-apps/api/event';
import { PlayingDrawer } from './components/PlayingDrawer';
import { MicSettings } from './components/MicSettings';



function App() {
  const [searchQuery, setSearchQuery] = useState('');
  const [activeTab, setActiveTab] = useState<TabType>('sounds');
  const [selectedCategory, setSelectedCategory] = useState('All');

  const [concurrentAudio, setConcurrentAudio] = useState(true);
  const [showAllOutputDevices, setShowAllOutputDevices] = useState(false);
  const [dbCategories, setDbCategories] = useState<string[]>([]);
  const [settingsTab, setSettingsTab] = useState<'devices' | 'general' | 'hotkeys'>('devices');
  const [showHelpDialog, setShowHelpDialog] = useState(false);
  const [isPlayingDrawerOpen, setIsPlayingDrawerOpen] = useState(false);
  const [ytDlpUpdate, setYtDlpUpdate] = useState<{ busy: boolean; error?: boolean; text?: string }>({ busy: false });
  const { view: currentView, updateView: setCurrentView, isLoading: viewLoading } = useViewPreference();

  const {
    getOutputDevices,
    selectedOutputDevice,
    virtualVolume,
    outputVolume,
    playingSounds,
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
  } = useAudio(showAllOutputDevices);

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
  const sounds = rawSounds.map(normalizeSoundHotkey);

  const {
    loading: hotkeysLoading,
    error: hotkeysError,
    getGlobalStopHotkey,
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

  const handleTabChange = (tab: TabType) => {
    setActiveTab(tab);
    if (tab === 'settings') {
      loadMicStatus();
      if (settingsTab === 'hotkeys') {
        reloadHotkeyBindings();
      }
    }
  };

  useEffect(() => {
    loadConcurrentAudioSetting();
    loadShowAllOutputDevicesSetting();
    loadCategories();
  }, []);

  useEffect(() => {
    const unlistenPlay = listen<string>('hotkey-play-sound', (event) => {
      const soundId = event.payload;
      console.log('[frontend] Received hotkey-play-sound event:', event);
      handlePlaySound(soundId);
    });

    const unlistenStop = listen('hotkey-stop-all-sounds', (event) => {
      console.log('[frontend] Received hotkey-stop-all-sounds event:', event);
      handleStopAllSounds();
    });

    return () => {
      unlistenPlay.then(f => f());
      unlistenStop.then(f => f());
    };
  }, [handlePlaySound, handleStopAllSounds]);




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

  const loadShowAllOutputDevicesSetting = async () => {
    try {
      const setting = await invoke<string | null>('get_setting', { key: 'show_all_output_devices' });
      if (setting !== null) {
        setShowAllOutputDevices(setting === 'true');
      }
    } catch (error) {
      console.error('Failed to load show all output devices setting:', error);
    }
  };

  const saveShowAllOutputDevicesSetting = async (value: boolean) => {
    try {
      await invoke('save_setting', { key: 'show_all_output_devices', value: value.toString() });
    } catch (error) {
      console.error('Failed to save show all output devices setting:', error);
    }
  };

  const handleShowAllOutputDevicesChange = (value: boolean) => {
    setShowAllOutputDevices(value);
    saveShowAllOutputDevicesSetting(value);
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
      hotkey: typeof sound.hotkey === 'string' ? undefined : sound.hotkey
    };
  }

  if (isLoading) {
    return (
      <div className="min-h-screen bg-black flex items-center justify-center">
        <div className="text-center space-y-4">
          <div className="loading-dots">
            <div></div>
            <div></div>
            <div></div>
          </div>
          <p className="text-gray-400 text-sm">Initializing soundboard...</p>
        </div>
      </div>
    );
  }

  const globalStopHotkeyRaw = getGlobalStopHotkey();
  const globalStopHotkey = globalStopHotkeyRaw ? parseHotkeyString(globalStopHotkeyRaw) : undefined;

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
      <div className="h-screen flex flex-col overflow-hidden" style={{ background: 'rgba(10,13,19,0.98)' }}>
        <Header
          virtualVolume={virtualVolume}
          outputVolume={outputVolume}
          onVirtualVolumeChange={handleVirtualVolumeChange}
          onOutputVolumeChange={handleOutputVolumeChange}
        />
        
        
      <Navigation activeTab={activeTab} onTabChange={handleTabChange} />

        <main className="flex flex-1 min-h-0 overflow-y-auto" style={{ background: 'rgba(10,13,19,0.98)' }}>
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
                    <div style={{ background: 'rgba(10, 13, 19, 0.98)', borderRadius: '1rem', padding: '1rem' }}>
                <div className="flex items-center justify-between mb-6">
                  <div className="flex items-center space-x-4 flex-1 max-w-md">
                    <div className="relative flex-1">
                      <Search className="absolute left-3 top-1/2 -translate-y-1/2 h-4 w-4 text-gray-500 pointer-events-none z-10" />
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
                          className="absolute right-3 top-1/2 -translate-y-1/2 text-gray-500 hover:text-gray-300 transition-colors duration-200 z-10"
                          title="Clear search"
                        >
                          <X className="h-4 w-4" />
                        </button>
                      )}
                    </div>
                  </div>
                  <div className="flex items-center gap-2">
                    {micStatus && !micStatus.active && (
                      <button
                        onClick={() => setShowHelpDialog(true)}
                        className="text-xs text-gray-400 hover:text-gray-200 mr-3"
                      >Nobody can hear me!</button>
                    )}
                    <ViewToggle view={currentView} onViewChange={setCurrentView} isLoading={viewLoading} />
                    <div className="relative group">
                      <button
                        onClick={handleImportAudio}
                        className="bg-gray-700 hover:bg-gray-600 text-white p-2 rounded-lg transition-colors duration-200"
                        title="Import Audio"
                      >
                        <Plus className="h-5 w-5" />
                      </button>
                      <div className="absolute bottom-full left-1/2 transform -translate-x-1/2 mb-2 px-2 py-1 bg-gray-800 text-white text-xs rounded opacity-0 group-hover:opacity-100 transition-opacity duration-200 whitespace-nowrap z-10 pointer-events-none">
                        Import audio
                      </div>
                    </div>
                    <button
                      onClick={() => setIsPlayingDrawerOpen(true)}
                      className="bg-gray-700 hover:bg-gray-600 text-white p-2 rounded-lg transition-colors duration-200"
                      title="Show Playing"
                    >
                      <ListMusic className="h-5 w-5" />
                    </button>
                    <button
                      onClick={handleStopAllSounds}
                      className="bg-red-600 hover:bg-red-700 text-white p-2 rounded-lg transition-colors duration-200"
                      title="Stop All Sounds"
                    >
                      <StopCircle className="h-5 w-5" />
                    </button>
                  </div>
                </div>


                {currentView === 'grid' ? (
                  <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4 gap-6 items-start">
                    {filteredSounds.map((sound, index) => (
                      <SoundCard
                        key={sound.id}
                        sound={sound}
                        isPlaying={playingSounds.has(sound.id)}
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
                  <div className="space-y-3">
                    {filteredSounds.map((sound) => (
                      <SoundListItem
                        key={sound.id}
                        sound={sound}
                        isPlaying={playingSounds.has(sound.id)}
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
                  <p className="text-sm text-gray-200">{sounds.length === 0 ? 'No sounds yet' : 'No sounds match'}</p>
                  {sounds.length === 0 && (
                    <p className="mt-1 text-sm text-gray-400">Import an audio file, or add one from YouTube.</p>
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
            <div className="w-full max-w-7xl px-6 py-6">
              <div>
                <YouTubeSearch onSoundAdded={loadSounds} />
              </div>
            </div>
          )}

          {showHelpDialog && (
            <div className="fixed inset-0 z-50 flex items-center justify-center">
              <div className="absolute inset-0 bg-black/70" onClick={() => setShowHelpDialog(false)}></div>
              <div className="relative bg-gray-900 border border-gray-800 rounded-lg shadow-xl max-w-lg w-full mx-4 p-6 space-y-4">
                <div className="flex items-center justify-between">
                  <h3 className="text-base font-semibold">Play sounds through your mic</h3>
                  <button onClick={() => setShowHelpDialog(false)} className="text-gray-400 hover:text-gray-200">
                    <X className="h-5 w-5" />
                  </button>
                </div>
                <p className="text-sm text-gray-300">Sounds aren't reaching a microphone yet.</p>
                <ol className="list-decimal list-inside text-sm text-gray-300 space-y-1">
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
                    onClick={async () => { setShowHelpDialog(false); setActiveTab('settings'); setSettingsTab('devices'); }}
                    className="btn btn-light"
                  >Open Settings</button>
                </div>
              </div>
            </div>
          )}

          

          {activeTab === 'settings' && (
            <div className="w-full px-6 py-6">
              <div className="space-y-4 max-w-2xl">
              <div className="flex gap-2">
                <button onClick={() => setSettingsTab('devices')} className={`px-3 py-1.5 rounded-md text-sm ${settingsTab === 'devices' ? 'bg-gray-700 text-white' : 'text-gray-400 hover:text-white'}`}>Devices</button>
                <button onClick={() => setSettingsTab('general')} className={`px-3 py-1.5 rounded-md text-sm ${settingsTab === 'general' ? 'bg-gray-700 text-white' : 'text-gray-400 hover:text-white'}`}>General</button>
                <button onClick={() => {
                  setSettingsTab('hotkeys');
                  reloadHotkeyBindings();
                }} className={`px-3 py-1.5 rounded-md text-sm ${settingsTab === 'hotkeys' ? 'bg-gray-700 text-white' : 'text-gray-400 hover:text-white'}`}>Hotkeys</button>
              </div>
              {settingsTab === 'devices' && (
                <>
                  <div className="panel">
                    <h3 className="text-base font-semibold">Output</h3>
                      <div className="space-y-4 mt-4">
                        <div className="flex items-center justify-between py-2">
                          <span className="text-sm text-gray-300">Play sounds on</span>
                          <select
                            value={selectedOutputDevice}
                            onChange={e => handleOutputDeviceChange(e.target.value)}
                            className="field w-72"
                          >
                            {getOutputDevices().map(device => (
                              <option key={device.name} value={device.name}>{device.name}</option>
                            ))}
                          </select>
                        </div>
                        <div className="py-2">
                          <label className="block text-sm text-gray-300 mb-1">Volume</label>
                          <div className="flex items-center gap-2">
                            <input
                              type="range"
                              min={0}
                              max={1}
                              step={0.01}
                              value={outputVolume}
                              onChange={e => handleOutputVolumeChange(parseFloat(e.target.value))}
                              className="w-full"
                            />
                            <span className="text-xs text-gray-100 min-w-[32px] text-right">{Math.round(outputVolume * 100)}%</span>
                          </div>
                        </div>
                      </div>
                  </div>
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
              {settingsTab === 'general' && (
                <>
                  <div className="panel space-y-4">
                    <h3 className="text-base font-semibold">General Settings</h3>
                    <div className="flex flex-col gap-3">
                      <label className="flex items-center space-x-2">
                        <input
                          type="checkbox"
                          checked={concurrentAudio}
                          onChange={e => handleConcurrentAudioChange(e.target.checked)}
                        className="rounded border-gray-600 bg-gray-700 text-gray-300 focus:ring-gray-500"
                        />
                        <span className="text-gray-300 text-sm">Allow concurrent audio (multiple sounds at once)</span>
                      </label>
                      <label className="flex items-center space-x-2">
                        <input
                          type="checkbox"
                          checked={showAllOutputDevices}
                          onChange={e => handleShowAllOutputDevicesChange(e.target.checked)}
                        className="rounded border-gray-600 bg-gray-700 text-gray-300 focus:ring-gray-500"
                        />
                        <span className="text-gray-300 text-sm">Show all output devices</span>
                      </label>
                    </div>
                  </div>
                  <div className="panel space-y-4">
                    <h3 className="text-base font-semibold">Debug</h3>
                    <div className="flex flex-wrap gap-2">
                    <button
                      onClick={debugAudioStatus}
                      className="btn"
                    >
                      Debug Audio Status
                    </button>
                    <button
                      onClick={async () => {
                        try {
                          await invoke('test_hotkey', { hotkey: 'Ctrl+1' });
                        } catch (error) {
                          console.error('Failed to test hotkey:', error);
                        }
                      }}
                      className="btn"
                    >
                      Test Hotkey (Ctrl+1)
                    </button>
                    <button
                      onClick={async () => {
                        try {
                          setYtDlpUpdate({ busy: true });
                          await invoke('update_yt_dlp');
                          setYtDlpUpdate({ busy: false, text: 'yt-dlp is up to date.' });
                        } catch (error) {
                          console.error('Failed to update yt-dlp:', error);
                          setYtDlpUpdate({ busy: false, error: true, text: String(error) });
                        }
                      }}
                      className="btn"
                    >
                      {ytDlpUpdate.busy ? 'Updating…' : 'Update yt-dlp'}
                    </button>
                    </div>
                    {ytDlpUpdate.text && (
                      <p role="status" className={ytDlpUpdate.error ? 'error-text' : 'text-sm text-gray-400'}>{ytDlpUpdate.text}</p>
                    )}
                  </div>
                </>
              )}
              {settingsTab === 'hotkeys' && (
                <>
                  <div className="panel space-y-4 mb-8">
                    <h3 className="text-base font-semibold">Hotkeys</h3>
                    {hotkeysError && (
                      <div className="text-red-400 text-sm">
                        Error: {hotkeysError}
                      </div>
                    )}
                    {hotkeysLoading && (
                      <div className="text-gray-400 text-sm">
                        Loading hotkeys...
                      </div>
                    )}
                    <div className="space-y-3">
                      <HotkeySetting
                        currentHotkey={globalStopHotkey}
                        onHotkeyChange={async (hotkey: Hotkey | null) => {
                          if (!hotkey) return;
                          try {
                            await invoke('register_global_stop_hotkey', { key: hotkey.key, modifiers: hotkey.modifiers });
                          } catch (e) {

                          }
                        }}
                      />
                    </div>
                    <div className="mt-6">
                      <h4 className="text-base font-semibold mb-2">Sound Hotkeys</h4>
                      <div className="divide-y divide-gray-800">
                        {sounds.map(sound => (
                          <div key={sound.id} className="flex items-center py-2 gap-3">
                            <span className="flex-1 truncate text-xs text-gray-400">{sound.name}</span>
                            <div style={{ minWidth: 0, flexShrink: 0 }}>
                              <HotkeyInput
                                value={typeof sound.hotkey === 'string' ? undefined : sound.hotkey}
                                onChange={(hotkey: Hotkey) => handleSetHotkey(sound.id, hotkey)}
                              />
                            </div>
                          </div>
                        ))}
                      </div>
                    </div>
                  </div>
                </>
              )}
              </div>
            </div>
          )}
        </main>
        {activeTab === 'sounds' && (
          <PlayingDrawer
            open={isPlayingDrawerOpen}
            onClose={() => setIsPlayingDrawerOpen(false)}
            soundsLookup={new Map(sounds.map(s => [s.id, s]))}
            playingIds={Array.from(playingSounds)}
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