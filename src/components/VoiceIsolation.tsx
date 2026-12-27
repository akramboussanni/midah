import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { VoiceStatus } from '../types';
import { MicTest } from './MicTest';
import { Select } from './Select';
import { Group, Row } from './Settings';
import { Check, FolderOpen } from 'lucide-react';

const models = [
  { value: 'dpdfnet2', label: 'DPDFNet2 HR', hint: 'Recommended · Lower CPU use than DPDFNet8', size: '11 MB' },
  { value: 'dpdfnet8', label: 'DPDFNet8 HR', hint: 'Stronger suppression · Higher CPU use', size: '15 MB' },
  { value: 'deepfilter', label: 'DeepFilterNet3', hint: 'Lower delay', size: '53 MB' },
  { value: 'voxlock', label: 'VoxLock', hint: 'Voice isolation', size: '80 MB' },
];

interface Props {
  /** Sounds reach a microphone; without that there's nothing to clean up. */
  micActive: boolean;
  settings?: boolean;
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

type Mode = 'Off' | VoiceStatus['strength'] | 'Voice isolation';
const levels: Mode[] = ['Off', 'Light', 'Balanced', 'Strong'];
const isolation: Mode[] = ['Off', 'Voice isolation'];
const mb = (bytes: number) => (bytes / 1048576).toFixed(1) + ' MB';

function activity(s: VoiceStatus) {
  switch (s.state) {
    case 'connecting': return 'Connecting mic…';
    case 'downloading': return s.progress == null ? 'Downloading…' : `Downloading ${Math.round(s.progress * 100)}%`;
    case 'verifying': return 'Checking file…';
    case 'loading': return 'Loading model…';
    case 'learning': return s.message ? 'No voice detected' : 'Learning voice…';
    case 'waiting': return 'Waiting for mic';
    case 'unsupported': return 'Update needed';
    case 'error': return 'Setup failed';
    default: return null;
  }
}

function useVoiceStatus() {
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let active = true;
    const un = listen<VoiceStatus>('voice-status', e => { if (active) setStatus(e.payload); });
    invoke<VoiceStatus>('get_voice_status').then(s => {
      if (active) setStatus(prev => prev ?? s);
    }).catch(e => setError(String(e)));
    return () => { active = false; un.then(f => f()); };
  }, []);

  return { status, setStatus, error, setError };
}

export const VoiceIsolation = ({ micActive, onUpdateEffect, busy, settings = false }: Props) => {
  const { status, setStatus, error, setError } = useVoiceStatus();
  const [pending, setPending] = useState<Mode | null>(null);
  const [open, setOpen] = useState(false);
  const panel = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);

  // Reconcile an event that arrived before the command response or listener.
  useEffect(() => {
    if (status && !['connecting', 'loading', 'downloading', 'verifying', 'learning', 'waiting'].includes(status.state) && !open) return;
    let active = true;
    const timer = window.setInterval(() => {
      invoke<VoiceStatus>('get_voice_status').then(s => {
        if (active) setStatus(s);
      }).catch(e => setError(String(e)));
    }, 1000);
    return () => { active = false; window.clearInterval(timer); };
  }, [status?.state, open]);

  useEffect(() => {
    if (!open) return;
    const outside = (e: MouseEvent) => {
      if (!panel.current?.contains(e.target as Node)) setOpen(false);
    };
    const escape = (e: KeyboardEvent) => {
      if (e.key === 'Escape') { setOpen(false); trigger.current?.focus(); }
    };
    document.addEventListener('mousedown', outside);
    document.addEventListener('keydown', escape);
    return () => {
      document.removeEventListener('mousedown', outside);
      document.removeEventListener('keydown', escape);
    };
  }, [open]);

  if (!status) return error ? <span className="text-xs text-danger-text">Mic status unavailable</span> : null;
  const deep = status.noiseModel !== 'voxlock';
  const selected = models.find(m => m.value === status.noiseModel) ?? models[3];
  const model = selected.label;
  const choices = deep ? levels : isolation;
  const mode: Mode = !status.enabled ? 'Off' : deep ? status.strength : 'Voice isolation';
  const failed = ['unsupported', 'error'].includes(status.state);
  const transferring = ['downloading', 'verifying'].includes(status.state);
  const label = pending ? (pending === 'Off' ? 'Restoring mic…' : 'Connecting mic…')
    : !micActive ? 'Off' : activity(status) ?? mode;
  const descriptions: Record<Mode, string> = {
    Off: 'Unfiltered mic. Lowest delay.',
    Light: 'Keep more of the room sound.',
    Balanced: 'Reduce everyday background noise.',
    Strong: 'Maximum reduction for typing and loud clicks.',
    'Voice isolation': 'Keep your voice and reduce other speakers.',
  };
  const configure = async (choice: Mode) => {
    if (pending || (choice === mode && !failed)) return;
    setPending(choice);
    setError('');
    try {
      await invoke('set_voice_isolation', {
        enabled: choice !== 'Off',
        strength: deep && choice !== 'Off' ? choice : null,
      });
      setStatus(await invoke<VoiceStatus>('get_voice_status'));
    } catch (e) {
      setError(String(e));
      await invoke<VoiceStatus>('get_voice_status').then(setStatus).catch(() => {});
    } finally { setPending(null); }
  };

  const chooseModel = async (value: string) => {
    if (busy || pending) return;
    setPending(mode);
    setError('');
    try {
      setStatus(await invoke<VoiceStatus>('set_noise_model', { model: value }));
    } catch (e) {
      setError(String(e));
    } finally { setPending(null); }
  };

  if (settings) return (
    <Group title="Noise suppression">
      <Row label="Model" hint={selected.hint}>
        {status.noiseSupported ? (
          <Select label="Noise suppression model" value={status.noiseModel} onChange={chooseModel}
            options={models} />
        ) : <span className="text-sm">{model}</span>}
      </Row>
      <Row label={deep ? 'Suppression strength' : 'Voice isolation'} hint={descriptions[mode]}>
        <Select label={deep ? 'Suppression strength' : 'Voice isolation'} value={mode}
          options={choices.filter(choice => micActive || choice === 'Off' || choice === mode)
            .map(value => ({ value, label: value === 'Voice isolation' ? 'On' : value }))}
          onChange={value => { if (!busy) configure(value as Mode); }} />
      </Row>
          {(!micActive || pending || activity(status) || error || mode === 'Voice isolation') && (
            <div className="space-y-2 px-4 py-3 text-sm" role="status">
              {error && <p className="break-words text-danger-text">{error}</p>}
              {!micActive ? <p>Enable “Play sounds into your mic” in Settings → Devices.</p>
                : pending ? <p>{label}</p>
                : transferring ? (
                  <>
                    <div className="flex items-center justify-between gap-2">
                      <span>{label}</span>
                      <button className="underline" onClick={() => configure('Off')}>Cancel</button>
                    </div>
                    <p className="break-all text-dim">{status.file}</p>
                    <div className="h-1 overflow-hidden rounded bg-control-hover">
                      <div className="h-full bg-fg" style={{ width: `${(status.progress ?? 0) * 100}%` }} />
                    </div>
                    <p className="tabular-nums text-dim">{mb(status.received)}{status.size ? ' / ' + mb(status.size) : ' received'}</p>
                  </>
                ) : failed ? (
                  <>
                    <p className="break-words text-danger-text">{status.message || 'Your microphone effect needs an update.'}</p>
                    {status.state === 'unsupported' && onUpdateEffect
                      ? <button disabled={busy} className="underline" onClick={onUpdateEffect}>Update mic effect</button>
                      : <button className="underline" onClick={() => configure(mode)}>Try again</button>}
                  </>
                ) : status.state === 'learning' ? (
                  <p>{status.message ? 'No voice detected. Check your input in Settings.' : 'Speak alone for three seconds. Midah saves a voice sample on this device.'}</p>
                ) : status.state === 'waiting' ? <p>Waiting for an app to use your mic.</p>
                : status.state === 'connecting' ? <p>Waiting for audio from the selected mic.</p>
                : status.state === 'loading' ? <p>Loading the voice model from disk…</p>
                : mode === 'Voice isolation' && <button className="underline" onClick={() => invoke('relearn_voice').catch(e => setError(String(e)))}>Learn my voice again</button>}
            </div>
          )}
      <MicTest key={`${model}-${mode}-${status.state}-${micActive}-${busy}`}
        filter={deep ? `${model} · ${mode}` : model}
        disabledReason={busy ? 'Connecting microphone…'
          : !micActive ? 'Enable your mic in Devices to test it.'
          : mode === 'Off' ? 'Turn on suppression to compare original and filtered audio.'
          : status.state !== 'on' ? 'Available when the filter is ready.' : ''} />
      {!deep && (
        <Row label="Voice sample" hint={status.learned ? 'Saved on this device · voice_sample.f32' : 'Speak alone for three seconds to teach VoxLock your voice.'}>
          <span className="text-sm text-dim">{status.learned ? 'Saved' : 'Not learned'}</span>
        </Row>
      )}
      <Row label="Model files" hint={model}>
        <span className="text-sm text-dim">
          {transferring ? activity(status) : (deep ? status.filterReady : status.installed) ? 'Installed' : selected.size + (status.noiseModel.startsWith('dpdfnet') ? ' + runtime if needed' : ' on first use')}
        </span>
      </Row>
      <Row label="Download folder" hint={<span className="select-text break-all">{status.folder}</span>}>
        <button className="btn flex items-center gap-2" onClick={() => {
          setError('');
          invoke('open_voice_folder').catch(e => setError(String(e)));
        }}>
          <FolderOpen size={15} /> Open folder
        </button>
      </Row>
    </Group>
  );

  return (
    <div ref={panel} className="relative flex items-center gap-2">
      {(pending || (micActive && activity(status)) || error) && (
        <span role="status" className={`text-xs ${failed || error ? 'text-danger-text' : 'text-dim'}`}>
          {error || failed ? 'Check General' : label}
        </span>
      )}
      <button ref={trigger} aria-expanded={open} aria-controls="noise-options"
        title={`${model} · ${label}`} aria-label={`Microphone mode, ${label}`}
        onClick={() => setOpen(v => !v)}
        className={`flex h-8 w-8 items-center justify-center rounded-lg transition-colors ${
          failed || error ? 'bg-control text-danger-text' : status.enabled && micActive
            ? 'bg-fg text-page hover:bg-dim' : 'bg-control text-dim hover:text-fg'
        }`}>
        <VoiceIcon off={!status.enabled || !micActive} className="h-4 w-4" />
      </button>
      {open && (
        <div id="noise-options" role="group" aria-label={model} className="popup absolute left-1/2 top-full z-50 mt-2 w-56 -translate-x-1/2 py-1 text-sm">
          {choices.map(choice => (
            <button key={choice} aria-pressed={mode === choice}
              disabled={busy || !!pending || (!micActive && choice !== 'Off')}
              title={!micActive ? 'Enable your microphone in Settings → Devices' : undefined}
              onClick={() => { setOpen(false); configure(choice); }}
              className="flex h-9 w-full items-center justify-between px-4 hover:bg-control disabled:opacity-50">
              {choice}
              {mode === choice && <Check size={16} />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
};
