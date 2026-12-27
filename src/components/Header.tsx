import { ArrowUpCircle, Mic, Volume2, X } from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';
import { useState } from 'react';
import { createPortal } from 'react-dom';
import { useUpdater } from '../hooks/useUpdater';
import { MicStatus } from '../types';
import { VoiceIsolation } from './VoiceIsolation';

interface HeaderProps {
  children: React.ReactNode;
  virtualVolume: number;
  outputVolume: number;
  onVirtualVolumeChange: (volume: number) => void;
  onOutputVolumeChange: (volume: number) => void;
  micStatus: MicStatus | null;
  micBusy: boolean;
}

export const Header = ({
  children,
  virtualVolume,
  outputVolume,
  onVirtualVolumeChange,
  onOutputVolumeChange,
  micStatus,
  micBusy,
}: HeaderProps) => {
  const { update, visible, dismiss, progress } = useUpdater();
  const [showDialog, setShowDialog] = useState(false);

  return (
    <header className="relative z-30 flex h-[52px] shrink-0 items-center gap-4 border-b border-line px-4 lg:gap-8 lg:px-6">
      {children}
      <div className="ml-auto flex items-center gap-3 min-[1100px]:gap-5">
        {visible && update && (
          <button
            onClick={() => setShowDialog(true)}
            className="flex h-8 items-center rounded-md bg-control px-2 text-sm hover:bg-control-hover"
            aria-label={`Update to v${update.version}`}
            title={update.is_linux ? `New version v${update.version} available` : `Update to v${update.version}`}
          >
            <ArrowUpCircle size={16} className="xl:hidden" />
            <span className="hidden xl:inline">Update v{update.version}</span>
          </button>
        )}
        <VoiceIsolation
          micActive={!!micStatus?.active}
          busy={micBusy}
        />
        <div className="flex items-center gap-2 min-[1100px]:gap-3">
          <Mic className="h-4 w-4 text-dim" />
          <input
            type="range"
            min="0"
            max="1"
            step="0.01"
            aria-label="Microphone mix volume"
            value={virtualVolume}
            onChange={(e) => onVirtualVolumeChange(parseFloat(e.target.value))}
            className="w-16 min-[1100px]:w-24"
          />
          <span className="w-9 text-xs tabular-nums text-dim">
            {Math.round(virtualVolume * 100)}%
          </span>
        </div>
        <div className="flex items-center gap-2 min-[1100px]:gap-3">
          <Volume2 className="h-4 w-4 text-dim" />
          <input
            type="range"
            min="0"
            max="1"
            step="0.01"
            aria-label="Local output volume"
            value={outputVolume}
            onChange={(e) => onOutputVolumeChange(parseFloat(e.target.value))}
            className="w-16 min-[1100px]:w-24"
          />
          <span className="w-9 text-xs tabular-nums text-dim">
            {Math.round(outputVolume * 100)}%
          </span>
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