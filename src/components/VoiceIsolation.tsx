import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { VoiceStatus } from '../types';

interface Props {
  /** Sounds reach a microphone; without that there's nothing to clean up. */
  micActive: boolean;
  /** Windows: re-run setup on the mic, which installs the newer effect. */
  onUpdateEffect?: () => void;
  busy: boolean;
}

const short = (s: VoiceStatus): string => {
  if (!s.enabled) return 'Off';
  switch (s.state) {
    case 'downloading':
      return `Downloading ${Math.round((s.progress ?? 0) * 100)}%`;
    case 'loading':
      return 'Starting…';
    case 'learning':
      return 'Learning your voice';
    case 'waiting':
      return 'Waiting for your mic';
    case 'unsupported':
      return 'Needs an update';
    case 'error':
      return 'Not working';
    default:
      return 'On';
  }
};

const detail = (s: VoiceStatus): string => {
  if (s.enabled) {
    switch (s.state) {
      case 'downloading':
        return 'Getting the voice model, about 80 MB. This happens once.';
      case 'learning':
        return 'Talk for a few seconds on your own so it learns your voice.';
      case 'waiting':
        return 'Starts when an app uses your mic.';
      case 'unsupported':
        return "Midah's effect on this mic needs an update first.";
      case 'error':
        return s.message ?? 'Something went wrong.';
    }
  }
  return "Removes noise and other people's voices from your mic. Your sounds aren't affected.";
};

export const VoiceIsolation = ({ micActive, onUpdateEffect, busy }: Props) => {
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const [saving, setSaving] = useState(false);
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    invoke<VoiceStatus>('get_voice_status').then(setStatus).catch(() => {});
    const un = listen<VoiceStatus>('voice-status', e => setStatus(e.payload));
    return () => {
      un.then(f => f());
    };
  }, []);

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpen(false);
    };
    const key = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false);
    document.addEventListener('mousedown', close);
    document.addEventListener('keydown', key);
    return () => {
      document.removeEventListener('mousedown', close);
      document.removeEventListener('keydown', key);
    };
  }, [open]);

  if (!status) return null;

  const toggle = async () => {
    const enabled = !status.enabled;
    setSaving(true);
    setOpen(enabled);
    try {
      setStatus(await invoke<VoiceStatus>('set_voice_isolation', { enabled }));
    } catch (e) {
      setStatus({ ...status, enabled, state: 'error', message: String(e) });
    } finally {
      setSaving(false);
    }
  };

  const failed = status.enabled && status.state === 'error';
  const usable = micActive || status.enabled;

  return (
    <div ref={root} className="relative flex items-center gap-3">
      <button type="button" aria-expanded={open} onClick={() => setOpen(o => !o)} className="text-left">
        <span className="block text-sm leading-tight text-fg">Noise suppression</span>
        <span className={`block text-xs ${failed ? 'text-danger-text' : 'text-dim'}`}>{short(status)}</span>
      </button>
      <button
        type="button"
        role="switch"
        aria-label="Noise suppression"
        aria-checked={status.enabled}
        disabled={saving || !usable}
        onClick={toggle}
        className={`relative h-5 w-9 flex-shrink-0 rounded-full transition-colors disabled:opacity-50 ${status.enabled ? 'bg-fg' : 'bg-control-hover'}`}
      >
        <span className={`absolute top-0.5 h-4 w-4 rounded-full transition-all ${status.enabled ? 'left-[18px] bg-page' : 'left-0.5 bg-fg'}`} />
      </button>
      {open && (
        <div className="popup absolute right-0 top-full z-50 mt-3 w-72 space-y-3 p-4 text-sm">
          <p className={failed ? 'error-text break-words' : 'text-fg'}>
            {usable ? detail(status) : 'Turn on your microphone in Settings first.'}
          </p>
          {status.enabled && status.state === 'downloading' && (
            <div className="h-1 overflow-hidden rounded bg-control-hover">
              <div className="h-full bg-fg transition-all" style={{ width: `${Math.round((status.progress ?? 0) * 100)}%` }} />
            </div>
          )}
          {status.enabled && (status.state === 'on' || status.state === 'learning') && (
            <p className="text-dim">Turn off Discord's own noise suppression, or it muffles your sounds.</p>
          )}
          {status.enabled && status.state === 'on' && (
            <button onClick={() => invoke('relearn_voice').catch(() => {})} className="btn">Learn my voice again</button>
          )}
          {status.enabled && status.state === 'unsupported' && onUpdateEffect && (
            <button disabled={busy} onClick={onUpdateEffect} className="btn btn-light">{busy ? 'Updating…' : 'Update'}</button>
          )}
        </div>
      )}
    </div>
  );
};
