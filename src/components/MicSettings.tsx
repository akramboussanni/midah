import { useState } from 'react';
import { MicStatus } from '../types';
import { VoiceIsolation } from './VoiceIsolation';

interface MicSettingsProps {
  status: MicStatus | null;
  busy: boolean;
  error: string | null;
  micVolume: number;
  onMicVolumeChange: (v: number) => void;
  onEnable: (deviceId: string) => void;
  onDisable: (deviceId: string) => void;
}

export const MicSettings = ({ status, busy, error, micVolume, onMicVolumeChange, onEnable, onDisable }: MicSettingsProps) => {
  const isWindows = status?.platform === 'windows';
  const devices = status?.devices ?? [];
  const wrapped = devices.find(d => d.enabled);
  const [picked, setPicked] = useState<string>('');
  const selected = picked || wrapped?.id || devices.find(d => d.is_default)?.id || devices[0]?.id || '';
  const selectedDevice = devices.find(d => d.id === selected);

  return (
    <div className="panel">
      <h3 className="text-base font-semibold">Microphone</h3>
      <div className="space-y-4 mt-4">
          {!status && <p className="text-sm text-gray-400">Checking…</p>}
          {status && !status.supported && (
            <p className="text-sm text-yellow-300">{status.message}</p>
          )}
          {status?.supported && (
            <>
              <p className="text-sm text-gray-300">
                {status.active
                  ? isWindows || status.mode === 'filter'
                    ? `Sounds play through ${wrapped?.label ?? 'your microphone'}.`
                    : 'Sounds play through "Midah Microphone", your default input while Midah is open.'
                  : 'Sounds aren\'t reaching a microphone yet.'}
              </p>
              <div className="flex items-center justify-between py-2 gap-3">
                <span className="text-sm text-gray-300">{isWindows ? 'Microphone' : 'Your microphone'}</span>
                <select
                  value={selected}
                  onChange={e => setPicked(e.target.value)}
                  className="field w-72"
                >
                  {devices.map(d => (
                    <option key={d.id} value={d.id}>{d.label}{d.is_default ? ' (default)' : ''}</option>
                  ))}
                </select>
              </div>
              <div className="flex gap-2">
                {selectedDevice?.enabled ? (
                  <button
                    disabled={busy}
                    onClick={() => onDisable(selected)}
                    className="btn"
                  >{isWindows ? 'Remove from this mic' : 'Turn off'}</button>
                ) : (
                  <button
                    disabled={busy || !selected}
                    onClick={() => onEnable(selected)}
                    className="btn btn-light"
                  >{busy ? 'Setting up…' : isWindows ? 'Play sounds through this mic' : (status.active ? 'Use this mic' : 'Turn on')}</button>
                )}
              </div>
              {isWindows && !selectedDevice?.enabled && (
                <p className="text-xs text-gray-500">Windows will ask for permission, and audio cuts out for a second.</p>
              )}
              {error && <p role="alert" className="error-text whitespace-pre-wrap">{error}</p>}
              {status.active && (
                <VoiceIsolation busy={busy} onUpdateEffect={isWindows && wrapped ? () => onEnable(wrapped.id) : undefined} />
              )}
              <div className="py-2">
                <label className="block text-sm text-gray-300 mb-1">Sound volume in mic</label>
                <div className="flex items-center gap-2">
                  <input
                    type="range"
                    min={0}
                    max={1}
                    step={0.01}
                    value={micVolume}
                    onChange={e => onMicVolumeChange(parseFloat(e.target.value))}
                    className="w-full"
                  />
                  <span className="text-xs text-gray-100 min-w-[32px] text-right">{Math.round(micVolume * 100)}%</span>
                </div>
              </div>
            </>
          )}
      </div>
    </div>
  );
};
