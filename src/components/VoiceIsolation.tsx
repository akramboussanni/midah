import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { VoiceStatus } from '../types';
import { Switch } from './Settings';

interface Props {
  /** Sounds reach a microphone; without that there's nothing to clean up. */
  micActive: boolean;
  /** Windows: re-run setup on the mic, which installs the newer effect. */
  onUpdateEffect?: () => void;
  busy: boolean;
}

const VoiceIcon = ({ off, className }: { off: boolean; className?: string }) => (
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" aria-hidden="true" className={className}>
    <path d="M2 10v3M6 6v11M10 3v18M14 8v7M18 5v13M22 10v3" opacity={off ? 0.6 : 1} />
    {off && <path d="M3 3l18 18" />}
  </svg>
);

/** Shown beside the icon, only while something is happening or needs the user. */
const badge = (s: VoiceStatus): string | null => {
  if (!s.enabled) return null;
  switch (s.state) {
    case 'downloading':
      return `Downloading ${Math.round((s.progress ?? 0) * 100)}%`;
    case 'loading':
      return 'Starting…';
    case 'learning':
      return s.message ? "Can't hear you" : 'Say something…';
    case 'unsupported':
      return 'Needs an update';
    case 'error':
      return 'Not working';
    default:
      return null;
  }
};

/** What's going on right now, and what to do about it. */
const now = (s: VoiceStatus): { title: string; text: string } => {
  if (!s.enabled) {
    return {
      title: "It's off",
      text: 'Turn it on, then talk for about 3 seconds so it learns your voice. The first time, it also downloads about 80 MB.',
    };
  }
  switch (s.state) {
    case 'downloading':
      return { title: 'Downloading, about 80 MB', text: "This happens once. Your mic works as usual, but isn't filtered yet." };
    case 'loading':
      return { title: 'Starting', text: "Your mic works as usual, but isn't filtered yet." };
    case 'learning':
      if (s.message) {
        return {
          title: "Midah can't hear you",
          text: "Talk at your normal volume. If you already are, check that your mic isn't muted, that it's turned up, and that the right one is picked in Settings. Your mic isn't filtered yet.",
        };
      }
      return {
        title: 'Say something for about 3 seconds',
        text: "It keeps the first voice it hears, so make sure nobody else is talking. Your mic isn't filtered until then.",
      };
    case 'waiting':
      return { title: 'Ready', text: 'It starts when an app, like Discord, uses your mic.' };
    case 'unsupported':
      return { title: 'Your mic needs an update', text: "Midah's part of this mic is too old for this. Your mic isn't filtered." };
    case 'error':
      return { title: "It's not working, so your mic isn't filtered", text: s.message ?? 'Turn it off and on to try again.' };
    default:
      return {
        title: "It's on and knows your voice",
        text: 'If people say you cut out, it may have learned someone else. Teach it your voice again.',
      };
  }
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
  const label = badge(status);
  const info = now(status);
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
    <div className="relative flex items-center gap-2" onMouseEnter={show} onMouseLeave={leave} onFocus={show} onBlur={leave}>
      {label && <span role="status" className={`text-xs ${failed ? 'text-danger-text' : 'text-fg'}`}>{label}</span>}
      <button
        type="button"
        aria-label={`Noise suppression, ${on ? 'on' : 'off'}`}
        aria-pressed={on}
        aria-describedby={open ? 'noise-suppression-info' : undefined}
        aria-disabled={saving || !usable}
        onClick={() => !saving && usable && toggle()}
        className={`flex h-8 w-8 items-center justify-center rounded-lg transition-colors ${
          failed ? 'bg-control text-danger-text' : on ? 'bg-fg text-page' : 'bg-control text-dim hover:text-fg'
        } ${usable ? '' : 'opacity-50'}`}
      >
        <VoiceIcon off={!on} className="h-4 w-4" />
      </button>
      {open && (
        <div id="noise-suppression-info" className="popup absolute right-0 top-full z-50 mt-2 w-80 text-sm">
          <div className="space-y-1 p-4">
            <div className="flex items-center justify-between gap-3">
              <p className="font-medium">Noise suppression</p>
              <Switch label="Noise suppression" checked={on} disabled={saving || !usable} onChange={toggle} />
            </div>
            <p className="text-dim">
              People hear only your voice. Your keyboard, background noise and anyone near you are removed from your mic. Your sounds still play in full.
            </p>
          </div>
          <div className="space-y-2 border-t border-line p-4">
            {usable ? (
              <>
                <p className={failed ? 'text-danger-text' : 'text-fg'}>{info.title}</p>
                {on && status.state === 'downloading' && (
                  <div className="h-1 overflow-hidden rounded bg-control-hover">
                    <div className="h-full bg-fg transition-all" style={{ width: `${Math.round((status.progress ?? 0) * 100)}%` }} />
                  </div>
                )}
                <p className="break-words text-dim">{info.text}</p>
                {on && status.state === 'on' && (
                  <button onClick={() => invoke('relearn_voice').catch(() => {})} className="btn w-full">Teach it my voice again</button>
                )}
                {on && status.state === 'unsupported' && onUpdateEffect && (
                  <button disabled={busy} onClick={onUpdateEffect} className="btn btn-light w-full">{busy ? 'Updating…' : 'Update'}</button>
                )}
              </>
            ) : (
              <p>Turn on "Play sounds into your mic" in Settings first.</p>
            )}
          </div>
          {on && !failed && (
            <p className="border-t border-line p-4 text-xs text-dim">
              Using Discord? Turn off its own noise suppression, or it will cut into your sounds.
            </p>
          )}
        </div>
      )}
    </div>
  );
};
