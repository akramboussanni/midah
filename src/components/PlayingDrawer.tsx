import React, { useEffect, useState } from 'react';
import { PlayButton } from './PlayButton';
import { X } from 'lucide-react';
import { Sound } from '../types';
import { PlaybackProgress } from './PlaybackProgress';
import { VolumeSlider } from './VolumeSlider';

interface PlayingDrawerProps {
  open: boolean;
  onClose: () => void;
  soundsLookup: Map<string, Sound>;
  playingIds: string[];
  pausedSounds: Map<string, number>;
  onPauseChange: (id: string, paused: boolean) => void;
  getPlaybackPosition?: (soundId: string) => Promise<number | null>;
  onSeek?: (soundId: string, position: number) => void;
  onStop?: (soundId: string) => void;
  onVolumeChange?: (soundId: string, volume: number) => void;
  onStopAll?: () => void;
}

export const PlayingDrawer: React.FC<PlayingDrawerProps> = ({ open, onClose, soundsLookup, pausedSounds, onPauseChange, playingIds, getPlaybackPosition, onSeek, onStop, onVolumeChange, onStopAll }) => {
  const [positions, setPositions] = useState<Record<string, number>>({});

  useEffect(() => {
    if (!open || !getPlaybackPosition || playingIds.length === 0) return;
    let mounted = true;
    const tick = async () => {
      if (!mounted) return;
      const updates: Record<string, number> = {};
      for (const id of playingIds) {
        if (pausedSounds.has(id)) continue;
        try {
          const pos = await getPlaybackPosition(id);
          if (pos !== null) updates[id] = pos;
        } catch {}
      }
      if (mounted) setPositions(prev => ({ ...prev, ...updates }));
    };
    const interval = setInterval(tick, 100);
    tick();
    return () => { mounted = false; clearInterval(interval); };
  }, [open, playingIds.join('|'), pausedSounds, getPlaybackPosition]);

  useEffect(() => {
    if (!open) return;
    const handler = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', handler);
    return () => window.removeEventListener('keydown', handler);
  }, [open, onClose]);

  return (
    <>
      {open && (
        <div className="fixed inset-0 bg-black/60 z-40" onClick={onClose} />
      )}
      <div className={`fixed top-0 right-0 h-full w-80 bg-raised border-l border-line transform transition-transform duration-200 z-50 ${open ? 'translate-x-0' : 'translate-x-full'}`}>
      <div className="flex items-center justify-between p-4 border-b border-line">
        <h3 className="text-base font-medium text-fg">Now playing</h3>
        <div className="flex items-center gap-2">
          {playingIds.length > 0 && onStopAll && (
            <button
              onClick={onStopAll}
              className="btn btn-danger"
            >
              Stop all
            </button>
          )}
          <button onClick={onClose} className="p-1 rounded hover:bg-control"><X className="h-4 w-4 text-dim" /></button>
        </div>
      </div>
      <div className="px-4 divide-y divide-line overflow-y-auto h-full">
        {playingIds.length === 0 && (
          <div className="py-4 text-sm text-dim">No sounds playing</div>
        )}
        {playingIds.map(id => {
          const sound = soundsLookup.get(id);
          if (!sound) return null;
          const duration = sound.duration || 0;
          const paused = pausedSounds.has(id);
          const currentTime = pausedSounds.get(id) ?? positions[id] ?? 0;
          return (
            <div key={id} className="py-4">
              <div className="flex items-center justify-between mb-2 gap-2">
                <div className="truncate text-sm font-medium text-fg" title={sound.name}>{sound.name}</div>
                <PlayButton name={sound.display_name || sound.name} isPlaying={!paused} paused={paused}
                  onClick={() => onPauseChange(id, !paused)} onStop={() => onStop?.(id)} />
              </div>
              <PlaybackProgress 
                duration={duration}
                currentTime={currentTime} disabled={paused}
                onSeek={onSeek ? (t) => onSeek(id, t) : undefined}
              />
              <div className="mt-3">
                <VolumeSlider 
                  value={sound.volume}
                  onChange={(v) => onVolumeChange && onVolumeChange(id, v)}
                />
              </div>
            </div>
          );
        })}
      </div>
      </div>
    </>
  );
};


