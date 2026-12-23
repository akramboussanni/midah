import { useState } from 'react';
import { ChevronDown, ChevronRight, Mic } from 'lucide-react';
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
  const [open, setOpen] = useState(true);
  const isWindows = status?.platform === 'windows';
  const devices = status?.devices ?? [];
  const wrapped = devices.find(d => d.enabled);
  const [picked, setPicked] = useState<string>('');
  const selected = picked || wrapped?.id || devices.find(d => d.is_default)?.id || devices[0]?.id || '';
  const selectedDevice = devices.find(d => d.id === selected);

  return (
    <div className="bg-gray-900/60 rounded-lg p-6 border border-gray-800 mb-6">
      <div className="flex items-center justify-between">
        <h3 className="text-lg font-mono font-semibold flex items-center gap-2">
          <Mic className="h-4 w-4 text-gray-400" /> Microphone
        </h3>
        <button onClick={() => setOpen(v => !v)} className="p-1 rounded hover:bg-gray-800">
          {open ? <ChevronDown className="h-4 w-4 text-gray-400" /> : <ChevronRight className="h-4 w-4 text-gray-400" />}
        </button>
      </div>
      {open && (
        <div className="space-y-4 mt-4">
          {!status && <p className="font-mono text-sm text-gray-400">Checking…</p>}
          {status && !status.supported && (
            <p className="font-mono text-sm text-yellow-300">{status.message}</p>
          )}
          {status?.supported && (
            <>
              <p className="font-mono text-sm text-gray-300">
                {status.active
                  ? isWindows || status.mode === 'filter'
                    ? `Sounds play through ${wrapped?.label ?? 'your microphone'}.`
                    : 'Sounds play through "Midah Microphone", your default input while Midah is open.'
                  : 'Sounds aren\'t reaching a microphone yet.'}
              </p>
              <div className="flex items-center justify-between py-2 gap-3">
                <span className="font-mono text-sm text-gray-300">{isWindows ? 'Microphone' : 'Your microphone'}</span>
                <select
                  value={selected}
                  onChange={e => setPicked(e.target.value)}
                  className="rounded border-gray-600 bg-gray-700 text-white px-2 py-1 max-w-xs"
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
                    className="px-3 py-1.5 text-xs bg-gray-700 hover:bg-gray-600 disabled:opacity-50 text-white rounded font-mono"
                  >{isWindows ? 'Remove from this mic' : 'Turn off'}</button>
                ) : (
                  <button
                    disabled={busy || !selected}
                    onClick={() => onEnable(selected)}
                    className="px-3 py-1.5 text-xs bg-white hover:bg-gray-200 disabled:opacity-50 text-black rounded font-mono"
                  >{busy ? 'Setting up…' : isWindows ? 'Play sounds through this mic' : (status.active ? 'Use this mic' : 'Turn on')}</button>
                )}
              </div>
              {isWindows && !selectedDevice?.enabled && (
                <p className="font-mono text-xs text-gray-500">Windows will ask for permission, and audio cuts out for a second.</p>
              )}
              {error && <p className="font-mono text-xs text-red-400 whitespace-pre-wrap">{error}</p>}
              {status.active && (
                <VoiceIsolation busy={busy} onUpdateEffect={isWindows && wrapped ? () => onEnable(wrapped.id) : undefined} />
              )}
              <div className="py-2">
                <label className="block font-mono text-sm text-gray-300 mb-1">Sound volume in mic</label>
                <div className="flex items-center gap-2">
                  <input
                    type="range"
                    min={0}
                    max={1}
                    step={0.01}
                    value={micVolume}
                    onChange={e => onMicVolumeChange(parseFloat(e.target.value))}
                    className="w-full accent-white h-2 rounded-lg appearance-none bg-white/20 focus:outline-none focus:ring-2 focus:ring-gray-500"
                    style={{ accentColor: 'white' }}
                  />
                  <span className="font-mono text-xs text-gray-100 min-w-[32px] text-right">{Math.round(micVolume * 100)}%</span>
                </div>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
};
