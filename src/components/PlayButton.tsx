import { Pause, Play, Square } from 'lucide-react';

interface Props {
  isPlaying: boolean;
  paused: boolean;
  name: string;
  onClick: () => void;
  onStop: () => void;
}

export function PlayButton({ isPlaying, paused, name, onClick, onStop }: Props) {
  const expanded = isPlaying || paused;
  const action = isPlaying ? 'Pause' : paused ? 'Resume' : 'Play';
  return (
    <div className={`flex h-10 shrink-0 overflow-hidden rounded-full bg-control transition-[width] duration-200 ease-out motion-reduce:transition-none ${expanded ? 'w-20' : 'w-10'}`}>
      <button type="button" onClick={onClick} title={action} aria-label={`${action} ${name}`}
        className={`relative grid h-10 w-10 shrink-0 place-items-center rounded-full transition-colors focus-visible:outline-offset-[-3px] motion-reduce:transition-none ${isPlaying ? 'bg-fg text-page hover:bg-white' : 'text-fg hover:bg-control-hover'}`}>
        <Play aria-hidden fill="currentColor" size={16}
          className={`absolute ml-0.5 transition duration-150 motion-reduce:transition-none ${isPlaying ? 'scale-50 opacity-0' : ''}`} />
        <Pause aria-hidden fill="currentColor" size={16}
          className={`absolute transition duration-150 motion-reduce:transition-none ${isPlaying ? '' : 'scale-50 opacity-0'}`} />
      </button>
      <button type="button" onClick={onStop} title="Stop" aria-label={`Stop ${name}`} disabled={!expanded} aria-hidden={!expanded}
        className={`grid h-10 w-10 shrink-0 place-items-center rounded-full text-dim transition hover:bg-control-hover hover:text-fg focus-visible:outline-offset-[-3px] motion-reduce:transition-none ${expanded ? '' : 'scale-75 opacity-0'}`}>
        <Square aria-hidden size={14} fill="currentColor" />
      </button>
    </div>
  );
}
