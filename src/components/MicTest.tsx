import { useEffect, useRef, useState } from 'react';
import { Mic, Pause, Play, RotateCcw, Square, X } from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';

interface TestStatus {
  recording: boolean;
  playing: boolean;
  paused: boolean;
  duration: number;
  position: number;
  level: number;
}

type Track = 'original' | 'filtered';
type Action = Track | 'record' | 'finish' | 'clear' | 'pause' | 'status';
const command = (action: Action) => invoke<TestStatus | null>('mic_test', { action });
const limit = 8;

export function MicTest({ disabledReason, filter }: { disabledReason: string; filter: string }) {
  const [test, setTest] = useState<TestStatus | null>(null);
  const [track, setTrack] = useState<Track>('filtered');
  const [error, setError] = useState('');
  const sequence = useRef(0);

  const run = async (action: Action) => {
    const request = ++sequence.current;
    if (action !== 'status') setError('');
    try {
      const result = await command(action);
      if (request !== sequence.current) return;
      setTest(result);
      if (action === 'original' || action === 'filtered') setTrack(action);
    } catch (e) {
      if (request !== sequence.current) return;
      setError(String(e));
      setTest(null);
      command('clear').catch(console.error);
    }
  };

  useEffect(() => () => {
    sequence.current++;
    command('clear').catch(console.error);
  }, []);

  useEffect(() => {
    if (!test?.recording && !test?.playing) return;
    let cancelled = false;
    let timer: number;
    const poll = async () => {
      await run('status');
      if (!cancelled) timer = window.setTimeout(poll, 90);
    };
    timer = window.setTimeout(poll, 90);
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [test?.recording, test?.playing]);

  const elapsed = test?.recording ? test.duration : test?.position ?? 0;
  const total = test?.recording ? limit : test?.duration ?? 0;
  const hint = disabledReason || (!test
    ? 'Record up to 8 seconds. Playback is local only.'
    : test.recording ? 'Speak or type. Your live mic stays on.'
    : test.paused ? 'Paused'
    : test.playing ? 'Switch versions while listening.'
    : 'Play either version of the same take.');

  return (
    <div className="space-y-3 px-4 py-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <p className="text-sm">Mic test</p>
          <p className="text-xs text-dim">{hint}</p>
        </div>
        {!test ? (
          <button className="btn gap-2" disabled={!!disabledReason} onClick={() => run('record')}>
            <Mic size={15} /> Record
          </button>
        ) : test.recording ? (
          <button className="btn gap-2" onClick={() => run('finish')}>
            <Square size={12} className="fill-current text-danger-text" /> Stop recording
          </button>
        ) : (
          <div className="flex items-center gap-1.5">
            {(['original', 'filtered'] as const).map(version => {
              const active = test.playing && track === version;
              const label = version === 'original' ? 'Original' : 'Filtered';
              return (
                <button key={version} aria-pressed={active}
                  aria-label={`${active ? 'Pause' : test.paused ? 'Resume' : 'Play'} ${label}` }
                  title={version === 'original' ? 'Before suppression' : filter}
                  onClick={() => run(active ? 'pause' : version)}
                  className={`btn h-9 gap-1.5 ${active ? 'btn-light' : ''}`}>
                  {active ? <Pause size={12} fill="currentColor" /> : <Play size={13} fill="currentColor" />}
                  {label}
                </button>
              );
            })}
            <button className="btn h-9 w-9 p-0" aria-label="Record again" title="Record again" onClick={() => run('record')}>
              <RotateCcw size={15} />
            </button>
            <button className="btn h-9 w-9 p-0" aria-label="Clear test" title="Clear test" onClick={() => run('clear')}>
              <X size={15} />
            </button>
          </div>
        )}
      </div>
      {test && (
        <div className="flex items-center gap-3 text-xs tabular-nums text-dim">
          {test.recording ? (
            <div className="flex h-4 w-24 items-center gap-0.5" aria-label="Mic level" role="meter"
              aria-valuemin={0} aria-valuemax={1} aria-valuenow={Math.min(1, test.level)}>
              {Array.from({ length: 16 }, (_, i) => (
                <span key={i} className={`h-3 flex-1 rounded-sm ${Math.sqrt(test.level) * 20 > i ? 'bg-fg' : 'bg-control-hover'}`} />
              ))}
            </div>
          ) : <span>{filter}</span>}
          <div className="h-1 flex-1 overflow-hidden rounded bg-control-hover">
            <div className={`h-full ${test.recording ? 'bg-danger-text' : 'bg-fg'}`}
              style={{ width: `${Math.min(100, 100 * elapsed / (total || 1))}%` }} />
          </div>
          <span>{elapsed.toFixed(1)} / {total.toFixed(1)} s</span>
        </div>
      )}
      {error && <p role="alert" className="text-xs text-danger-text">{error}</p>}
    </div>
  );
}
