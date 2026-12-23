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

const VoiceIcon = ({ className }: { className?: string }) => (
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" aria-hidden="true" className={className}>
    <path d="M2 10v3M6 6v11M10 3v18M14 8v7M18 5v13M22 10v3" />
  </svg>
);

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
  const hide = useRef<number>();

  useEffect(() => {
    invoke<VoiceStatus>('get_voice_status').then(setStatus).catch(() => {});
    const un = listen<VoiceStatus>('voice-status', e => setStatus(e.payload));
    return () => {
      un.then(f => f());
    };
  }, []);

  if (!status) return null;

  const toggle = async () => {
    const enabled = !status.enabled;
    setSaving(true);
    setOpen(true);
    try {
      setStatus(await invoke<VoiceStatus>('set_voice_isolation', { enabled }));
    } catch (e) {
      setStatus({ ...status, enabled, state: 'error', message: String(e) });
    } finally {
      setSaving(false);
    }
  };

  const on = status.enabled;
  const failed = on && ['error', 'unsupported'].includes(status.state);
  const working = on && ['downloading', 'loading', 'learning'].includes(status.state);
  const usable = micActive || on;

  // A short delay, so the pointer can cross into the panel to use its button.
  const show = () => {
    window.clearTimeout(hide.current);
    setOpen(true);
  };
  const leave = () => {
    hide.current = window.setTimeout(() => setOpen(false), 150);
  };

  return (
    <div className="relative" onMouseEnter={show} onMouseLeave={leave} onFocus={show} onBlur={leave}>
      <button
        type="button"
        aria-label="Noise suppression"
        aria-pressed={on}
        aria-describedby="noise-suppression-info"
        aria-disabled={saving || !usable}
        onClick={() => !saving && usable && toggle()}
        className={`flex h-8 w-8 items-center justify-center rounded-lg transition-colors ${
          failed ? 'bg-control text-danger-text' : on ? 'bg-fg text-page' : 'bg-control text-dim hover:text-fg'
        } ${usable ? '' : 'opacity-50'}`}
      >
        <VoiceIcon className={`h-4 w-4 ${working ? 'animate-pulse' : ''}`} />
      </button>
      {open && (
        <div id="noise-suppression-info" role="tooltip" className="popup absolute right-0 top-full z-50 mt-2 w-72 space-y-2 p-4 text-sm">
          <div className="flex items-baseline justify-between gap-3">
            <p className="font-medium">Noise suppression</p>
            <p className={`text-xs ${failed ? 'text-danger-text' : 'text-dim'}`}>{short(status)}</p>
          </div>
          <p className={failed ? 'error-text break-words' : 'text-dim'}>
            {usable ? detail(status) : 'Turn on "Play sounds into your mic" in Settings first.'}
          </p>
          {on && status.state === 'downloading' && (
            <div className="h-1 overflow-hidden rounded bg-control-hover">
              <div className="h-full bg-fg transition-all" style={{ width: `${Math.round((status.progress ?? 0) * 100)}%` }} />
            </div>
          )}
          {on && ['on', 'learning'].includes(status.state) && (
            <p className="text-dim">Turn off Discord's own noise suppression, or it muffles your sounds.</p>
          )}
          {on && status.state === 'on' && (
            <button onClick={() => invoke('relearn_voice').catch(() => {})} className="btn w-full">Learn my voice again</button>
          )}
          {on && status.state === 'unsupported' && onUpdateEffect && (
            <button disabled={busy} onClick={onUpdateEffect} className="btn btn-light w-full">{busy ? 'Updating…' : 'Update'}</button>
          )}
          {usable && !working && <p className="text-xs text-dim">Click the icon to turn it {on ? 'off' : 'on'}.</p>}
        </div>
      )}
    </div>
  );
};
