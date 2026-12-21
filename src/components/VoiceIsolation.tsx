import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { VoiceStatus } from '../types';

interface Props {
  /** Windows: re-run setup on the mic, which installs the newer effect. */
  onUpdateEffect?: () => void;
  busy: boolean;
}

const line = (s: VoiceStatus): string | null => {
  switch (s.state) {
    case 'downloading':
      return `Downloading the voice model (about 80 MB)… ${Math.round((s.progress ?? 0) * 100)}%`;
    case 'loading':
      return 'Starting…';
    case 'learning':
      return 'Talk for a few seconds on your own so it learns your voice.';
    case 'on':
      return 'Only your voice goes through. Sounds aren\'t affected.';
    case 'waiting':
      return 'Starts when an app uses your mic.';
    case 'unsupported':
      return 'Midah\'s effect on this mic needs an update first.';
    case 'error':
      return s.message ?? 'Something went wrong.';
    default:
      return null;
  }
};

export const VoiceIsolation = ({ onUpdateEffect, busy }: Props) => {
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    invoke<VoiceStatus>('get_voice_status').then(setStatus).catch(() => {});
    const un = listen<VoiceStatus>('voice-status', e => setStatus(e.payload));
    return () => {
      un.then(f => f());
    };
  }, []);

  if (!status) return null;

  const toggle = async () => {
    setSaving(true);
    try {
      setStatus(await invoke<VoiceStatus>('set_voice_isolation', { enabled: !status.enabled }));
    } catch (e) {
      setStatus({ ...status, state: 'error', message: String(e) });
    } finally {
      setSaving(false);
    }
  };

  const text = status.enabled ? line(status) : null;

  return (
    <div className="py-2 border-t border-gray-800 pt-4">
      <div className="flex items-center justify-between gap-3">
        <span className="font-mono text-sm text-gray-300">Remove other voices</span>
        <button
          role="switch"
          aria-checked={status.enabled}
          disabled={saving}
          onClick={toggle}
          className={`relative w-10 h-5 rounded-full transition-colors disabled:opacity-50 ${status.enabled ? 'bg-white' : 'bg-gray-600'}`}
        >
          <span className={`absolute top-0.5 h-4 w-4 rounded-full transition-all ${status.enabled ? 'left-[22px] bg-black' : 'left-0.5 bg-white'}`} />
        </button>
      </div>
      {text && (
        <p className={`font-mono text-xs mt-2 ${status.state === 'error' ? 'text-red-400' : 'text-gray-400'}`}>{text}</p>
      )}
      {status.enabled && status.state === 'downloading' && (
        <div className="h-1 mt-2 rounded bg-gray-700 overflow-hidden">
          <div className="h-full bg-white transition-all" style={{ width: `${Math.round((status.progress ?? 0) * 100)}%` }} />
        </div>
      )}
      {status.enabled && status.state === 'unsupported' && onUpdateEffect && (
        <button
          disabled={busy}
          onClick={onUpdateEffect}
          className="mt-2 px-3 py-1.5 text-xs bg-white hover:bg-gray-200 disabled:opacity-50 text-black rounded font-mono"
        >{busy ? 'Updating…' : 'Update'}</button>
      )}
      {status.enabled && (status.state === 'on' || status.state === 'learning') && (
        <>
          {status.state === 'on' && (
            <button
              onClick={() => invoke('relearn_voice').catch(() => {})}
              className="mt-2 text-xs font-mono text-gray-400 hover:text-gray-200 underline underline-offset-2"
            >Learn my voice again</button>
          )}
          <p className="font-mono text-xs text-gray-500 mt-2">Turn off noise suppression in Discord, or it muffles your sounds.</p>
        </>
      )}
    </div>
  );
};
