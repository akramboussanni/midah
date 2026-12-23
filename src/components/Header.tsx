import { Music, Mic, Volume2, Minus, X, Maximize2, Minimize2, MessageCircle } from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { useState, useEffect } from 'react';
import { createPortal } from 'react-dom';
import { useUpdater } from '../hooks/useUpdater';
import { MicStatus } from '../types';
import { VoiceIsolation } from './VoiceIsolation';

interface HeaderProps {
  virtualVolume: number;
  outputVolume: number;
  onVirtualVolumeChange: (volume: number) => void;
  onOutputVolumeChange: (volume: number) => void;
  micStatus: MicStatus | null;
  micBusy: boolean;
  onUpdateMicEffect: (deviceId: string) => void;
}

export const Header = ({
  virtualVolume,
  outputVolume,
  onVirtualVolumeChange,
  onOutputVolumeChange,
  micStatus,
  micBusy,
  onUpdateMicEffect,
}: HeaderProps) => {
  const [isMaximized, setIsMaximized] = useState(false);
  const [appVersion, setAppVersion] = useState<string>('0.0.0');
  const { update, visible, dismiss, progress } = useUpdater();
  const [showDialog, setShowDialog] = useState(false);


  useEffect(() => {
    const fetchVersion = async () => {
      try {
        const version = await invoke<string>('get_app_version');
        setAppVersion(version);
      } catch (error) {
        console.error('Failed to fetch app version:', error);
      }
    };
    
    fetchVersion();
  }, []);

  // The window can also be maximized by double-clicking the bar, snapping or a system shortcut.
  useEffect(() => {
    const appWindow = getCurrentWindow();
    const sync = () => {
      appWindow.isMaximized().then(setIsMaximized).catch(console.error);
    };
    sync();
    const unlisten = appWindow.onResized(sync);
    return () => {
      unlisten.then(f => f());
    };
  }, []);

  const handleMinimize = async () => {
    try {
      await invoke('minimize_window');
    } catch (error) {
      console.error('Failed to minimize window:', error);
    }
  };

  const handleMaximize = async () => {
    try {
      await invoke('toggle_maximize');
    } catch (error) {
      console.error('Failed to toggle maximize window:', error);
    }
  };

  // Windows drags the bar natively (see .title-bar in index.css) and never sends these events.
  // Elsewhere, wait for the pointer to move: starting on mousedown, as data-tauri-drag-region does,
  // hands the pointer to the window manager and swallows double-clicks on Linux.
  const handleTitleBarMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0 || (e.target as Element).closest('button')) return;
    const { screenX, screenY } = e;
    const stop = () => {
      window.removeEventListener('mousemove', move);
      window.removeEventListener('mouseup', stop);
    };
    const move = (m: MouseEvent) => {
      if (!(m.buttons & 1)) return stop();
      if (Math.hypot(m.screenX - screenX, m.screenY - screenY) < 3) return;
      stop();
      getCurrentWindow().startDragging().catch(console.error);
    };
    window.addEventListener('mousemove', move);
    window.addEventListener('mouseup', stop);
  };

  const handleTitleBarDoubleClick = (e: React.MouseEvent) => {
    if (!(e.target as Element).closest('button')) handleMaximize();
  };

  const handleClose = async () => {
    try {
      await invoke('close_window');
    } catch (error) {
      console.error('Failed to close window:', error);
    }
  };

  const windowsMic = micStatus?.platform === 'windows' ? micStatus.devices.find(d => d.enabled) : undefined;

  return (
    <header className="relative flex-shrink-0 z-30">

      <div 
        className="h-8 border-b border-line flex items-center justify-between px-4 title-bar"
        onMouseDown={handleTitleBarMouseDown}
        onDoubleClick={handleTitleBarDoubleClick}
      >
        <div className="flex items-center space-x-2">
          <div className="relative">
            <Music className="h-4 w-4 text-fg" />
          </div>
          <span className="text-sm text-fg">Midah Soundboard</span>
        </div>
        <div className="flex items-center space-x-2">
          <button
            onClick={async () => {
              try {
                await invoke('open_browser', { url: 'https://discord.gg/9sj6EX8Usw' });
              } catch (error) {
                console.error('Failed to open Discord link:', error);
              }
            }}
            className="px-2 py-0.5 text-sm text-dim hover:text-fg hover:bg-control-hover rounded mr-1 flex items-center space-x-1"
            title="Join our Discord server"
          >
            <MessageCircle className="h-3 w-3" />
            <span>Discord</span>
          </button>
          {visible && update && (
            <button
              onClick={() => setShowDialog(true)}
              className="rounded bg-fg px-2 text-sm text-page hover:bg-dim mr-1"
              title={update.is_linux ? `New version v${update.version} available` : `Update to v${update.version}`}
            >
              {update.is_linux ? `New v${update.version}` : `Update v${update.version}`}
            </button>
          )}
          <button
            onClick={handleMinimize}
            className="w-6 h-6 flex items-center justify-center text-dim hover:text-fg hover:bg-control-hover rounded transition-colors duration-200"
            title="Minimize"
          >
            <Minus className="h-3 w-3" />
          </button>
          <button
            onClick={handleMaximize}
            className="w-6 h-6 flex items-center justify-center text-dim hover:text-fg hover:bg-control-hover rounded transition-colors duration-200"
            title={isMaximized ? "Restore" : "Maximize"}
          >
            {isMaximized ? <Minimize2 className="h-3 w-3" /> : <Maximize2 className="h-3 w-3" />}
          </button>
          <button
            onClick={handleClose}
            className="w-6 h-6 flex items-center justify-center text-dim hover:text-fg hover:bg-danger rounded transition-colors duration-200"
            title="Close"
          >
            <X className="h-3 w-3" />
          </button>
        </div>
      </div>


      <div className="px-6 py-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center space-x-3">
            <div className="relative">
              <Music className="h-6 w-6 text-fg" />
            </div>
            <div>
              <h1 className="text-base font-medium leading-tight text-fg">midah</h1>
              <p className="text-xs text-dim">v{appVersion}</p>
            </div>
          </div>
          
          <div className="flex items-center space-x-6">
            <VoiceIsolation
              micActive={!!micStatus?.active}
              busy={micBusy}
              onUpdateEffect={windowsMic ? () => onUpdateMicEffect(windowsMic.id) : undefined}
            />
            <div className="flex items-center space-x-3">
              <Mic className="h-4 w-4 text-dim" />
              <input
                type="range"
                min="0"
                max="1"
                step="0.01"
                value={virtualVolume}
                onChange={(e) => onVirtualVolumeChange(parseFloat(e.target.value))}
                className="w-24"
              />
              <span className="text-xs text-dim w-8">
                {Math.round(virtualVolume * 100)}%
              </span>
            </div>


            <div className="flex items-center space-x-3">
              <Volume2 className="h-4 w-4 text-dim" />
              <input
                type="range"
                min="0"
                max="1"
                step="0.01"
                value={outputVolume}
                onChange={(e) => onOutputVolumeChange(parseFloat(e.target.value))}
                className="w-24"
              />
              <span className="text-xs text-dim w-8">
                {Math.round(outputVolume * 100)}%
              </span>
            </div>
          </div>
        </div>
      </div>
      {showDialog && update && typeof document !== 'undefined' && createPortal(
        (
          <div className="fixed inset-0 z-[1000] flex items-center justify-center">
            <div className="absolute inset-0 bg-black/60" onClick={() => { setShowDialog(false); }} />
            <div className="popup relative max-w-2xl w-full mx-4 p-4">
              <div className="flex items-center justify-between mb-2">
                <h3 className="text-base font-medium">Update v{update.version}</h3>
                <button onClick={() => { setShowDialog(false); dismiss(); }} className="text-dim hover:text-fg">
                  <X className="h-4 w-4" />
                </button>
              </div>
              <div className="max-h-[50vh] overflow-y-auto ">
                <pre className="whitespace-pre-wrap break-words text-sm text-fg">{update.changelog}</pre>
              </div>
              {update.is_linux && (
                <div className="mt-3">
                  <p className="text-sm text-fg">
                    Click "View Release" to see the latest version and download instructions. Autoinstaller is not available on Linux.
                  </p>
                </div>
              )}
              <div className="flex items-center gap-2 mt-3 justify-end">
                <button onClick={() => { setShowDialog(false); dismiss(); }} className="btn ">
                  Later
                </button>
                {update.is_linux ? (
                  <button
                    onClick={async () => {
                      try {
                        if (update.github_release_url) {
                          await invoke('open_browser', { url: update.github_release_url });
                        }
                      } catch (e) {
                        console.error('Failed to open GitHub release:', e);
                        alert(`Failed to open GitHub release: ${e}`);
                      }
                    }}
                    className="btn btn-light"
                  >
                    View Release
                  </button>
                ) : (
                  <button
                    onClick={async () => {
                      try {
                        if (update.msi_url) {
                          await invoke('download_and_install_update', { msiUrl: update.msi_url });
                        }
                      } catch (e) {
                        console.error('Failed to update:', e);
                        alert(`Failed to start update: ${e}`);
                      }
                    }}
                    disabled={['downloading','launching','launched'].includes(progress?.status || '')}
                    className={`btn btn-light ${
                      ['downloading','launching','launched'].includes(progress?.status || '')
                        ? 'cursor-not-allowed'
                        : ''
                    }`}
                  >
                                         {progress?.status === 'downloading'
                       ? 'Downloading...'
                      : progress?.status === 'launching'
                      ? 'Launching...'
                      : progress?.status === 'launched'
                      ? 'Installer launched'
                      : 'Update Now'}
                  </button>
                )}
              </div>
            </div>
          </div>
        ),
        document.body
      )}
    </header>
  );
}; 