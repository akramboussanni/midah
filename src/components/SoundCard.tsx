import { useState, useEffect } from 'react';
import { Headphones } from 'lucide-react';
import { PlaybackProgress } from './PlaybackProgress';
import { PlayButton } from './PlayButton';
import { SoundVolumeSlider } from './SoundVolumeSlider';
import { SoundMenuButton } from './SoundMenuButton';
import { Sound, Hotkey } from '../types';
import { formatTime, hotkeyToString } from '../format';

interface SoundCardProps {
  sound: Sound;
  isPlaying: boolean;
  pausedAt?: number;
  onPauseChange: (id: string, paused: boolean) => void;
  isPlayingLocalOnly: boolean;
  onPlay: (soundId: string, localOnly?: boolean) => void;
  onStop: (soundId: string) => void;
  onVolumeChange: (soundId: string, volume: number) => void;
  onRemove: (soundId: string, deleteFile: boolean) => void | Promise<void>;
  onPlayLocal: (soundId: string) => void;
  onSetStartPosition: (soundId: string, position: number) => void;
  onSetHotkey: (soundId: string, hotkey: Hotkey) => void;
  onSetCategories: (soundId: string, categories: string[]) => void;
  onSetDisplayName: (soundId: string, displayName: string | null) => void;
  availableCategories: string[];
  onSeek?: (soundId: string, position: number) => void;
  getPlaybackPosition?: (soundId: string) => Promise<number | null>;
  index: number;
}

export const SoundCard = ({ 
  sound, 
  isPlaying, 
  pausedAt,
  onPauseChange,
  isPlayingLocalOnly,
  onPlay, 
  onStop, 
  onVolumeChange, 
  onRemove,
  onPlayLocal,
  onSetStartPosition,
  onSetHotkey,
  onSetCategories,
  onSetDisplayName,
  availableCategories,
  onSeek,
  getPlaybackPosition,
  index 
}: SoundCardProps) => {
  const [currentTime, setCurrentTime] = useState(0);

  useEffect(() => {
    if (!isPlaying) setCurrentTime(0);
  }, [isPlaying]);

  const paused = pausedAt !== undefined;
  const duration = sound.duration || 0;
  const name = sound.display_name || sound.name;
  const hotkey = hotkeyToString(sound.hotkey);

  const handleSeek = (newTime: number) => {
    if (!isPlaying || !duration || !onSeek) return;
    onSeek(sound.id, newTime);
    setCurrentTime(newTime);
  };

  return (
    <div className="slide-in rounded-lg border border-line bg-sunken" style={{ animationDelay: `${index * 50}ms` }}>
      <div className="flex items-center gap-3 p-4 pb-3">
        <PlayButton isPlaying={isPlaying} paused={paused} name={name}
          onClick={() => isPlaying || paused ? onPauseChange(sound.id, isPlaying) : onPlay(sound.id)}
          onStop={() => onStop(sound.id)} />
        <div className="min-w-0 flex-1">
          <h3 className="truncate text-sm font-medium" title={sound.name}>{name}</h3>
          <p className="flex items-center gap-2 text-xs text-dim">
            {isPlayingLocalOnly && (
              <span title="Only you hear this" className="flex-shrink-0"><Headphones className="h-3 w-3 text-fg" /></span>
            )}
            {duration > 0 && (
              <span className="flex-shrink-0">{isPlaying || paused ? `${formatTime(pausedAt ?? currentTime)} / ${formatTime(duration)}` : formatTime(duration)}</span>
            )}
            {hotkey && <span className="truncate text-fg">{hotkey}</span>}
          </p>
        </div>
        <div className="-mr-2 flex-shrink-0">
          <SoundMenuButton
            sound={sound}
            onRemove={onRemove}
            onPlayLocal={onPlayLocal}
            onSetStartPosition={onSetStartPosition}
            onVolumeChange={onVolumeChange}
            onSetHotkey={onSetHotkey}
            onSetCategories={onSetCategories}
            onSetDisplayName={onSetDisplayName}
            availableCategories={availableCategories}
          />
        </div>
      </div>

      {/* The divider doubles as the progress bar, so the card keeps its size while playing. */}
      <div className="flex h-3 items-center">
        {(isPlaying || paused) && duration > 0 ? (
          <PlaybackProgress
            bare
            duration={duration}
            currentTime={pausedAt ?? currentTime}
            disabled={paused}
            onTime={setCurrentTime}
            onSeek={handleSeek}
            isPlaying={isPlaying}
            soundId={sound.id}
            getPlaybackPosition={getPlaybackPosition}
          />
        ) : (
          <div className="h-px w-full bg-line" />
        )}
      </div>

      <div className="px-4 pb-3 pt-1.5">
        <SoundVolumeSlider soundId={sound.id} volume={sound.volume} onVolumeChange={onVolumeChange} />
      </div>
    </div>
  );
};
