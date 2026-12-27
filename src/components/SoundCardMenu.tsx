import React, { useEffect, useRef, useState } from 'react';
import ReactDOM from 'react-dom';
import { ChevronLeft, Pencil, Headphones, Trash2, Check, Folder, Plus, Clock, Keyboard, Type, Copy, X, ChevronRight } from 'lucide-react';
import { Sound, Hotkey } from '../types';
import { HotkeyInput } from './HotkeyInput';
import { VolumeSlider } from './VolumeSlider';

interface SoundCardMenuProps {
  sound: Sound;
  anchorRect: DOMRect | null;
  onClose: () => void;
  onRemove: (soundId: string, deleteFile: boolean) => void | Promise<void>;
  onPlayLocal: (soundId: string) => void;
  onSetStartPosition: (soundId: string, position: number) => void;
  onSetHotkey: (soundId: string, hotkey: Hotkey) => void;
  onSetCategories: (soundId: string, categories: string[]) => void;
  onSetDisplayName: (soundId: string, displayName: string | null) => void;
  availableCategories: string[];
  onVolumeChange: (soundId: string, volume: number) => void;
}

const formatTime = (seconds: number): string => {
  const mins = Math.floor(seconds / 60);
  const secs = Math.floor(seconds % 60);
  return `${mins}:${secs.toString().padStart(2, '0')}`;
};

export const SoundCardMenu: React.FC<SoundCardMenuProps> = ({
  sound,
  anchorRect,
  onClose,
  onRemove,
  onPlayLocal,
  onSetStartPosition,
  onSetHotkey,
  onSetCategories,
  onSetDisplayName,
  availableCategories,
  onVolumeChange,
}) => {
  const menuRef = useRef<HTMLDivElement>(null);
  const [page, setPage] = useState<'main' | 'categories' | 'edit'>('main');
  const [copyState, setCopyState] = useState<'idle' | 'copied' | 'manual'>('idle');
  const [seconds, setSeconds] = useState<string | null>(null);
  const row = 'flex h-9 w-full items-center gap-2 px-4 text-left hover:bg-control';
  const menuWidth = 240;
  const [startPosition, setStartPosition] = useState(sound.startPosition ?? 0);
  const [displayName, setDisplayName] = useState(sound.display_name || '');
  const [showNewCategoryInput, setShowNewCategoryInput] = useState(false);
  const [newCategoryName, setNewCategoryName] = useState('');

  const [showRemoveDialog, setShowRemoveDialog] = useState(false);

  const current = sound.categories?.length ? sound.categories : sound.category ? [sound.category] : [];
  const summary = current.length > 1 ? `${current.length} selected` : current[0] || 'None';
  const duration = sound.duration || 0;

  const dirty = startPosition !== (sound.startPosition ?? 0) || displayName.trim() !== (sound.display_name || '');
  const back = () => {
    setPage('main');
    setSeconds(null);
    setShowNewCategoryInput(false);
    setCopyState('idle');
  };

  const saveEdits = async () => {
    if (startPosition !== (sound.startPosition ?? 0)) {
      await onSetStartPosition(sound.id, startPosition);
    }
    if (displayName.trim() !== (sound.display_name || '')) {
      await onSetDisplayName(sound.id, displayName.trim() || null);
    }
    onClose();
  };

  useEffect(() => {
    const handleClickOutside = (event: MouseEvent) => {
      if (showRemoveDialog) return;
      
      // Check if the click is on the menu button itself (which should toggle the menu)
      const target = event.target as Element;
      const isMenuButton = target.closest && target.closest('[data-menu-button]');
      
      if (menuRef.current && !menuRef.current.contains(target) && !isMenuButton) {
        onClose();
      }
    };
    document.addEventListener('mousedown', handleClickOutside);
    return () => document.removeEventListener('mousedown', handleClickOutside);
  }, [onClose, showRemoveDialog]);

  React.useLayoutEffect(() => {
    const el = menuRef.current;
    if (!el || !anchorRect) return;
    const reposition = () => {
      const margin = 8;
      const left = Math.max(margin, Math.min(anchorRect.left, window.innerWidth - menuWidth - margin));
      const below = anchorRect.bottom + 4;
      const above = anchorRect.top - 4 - el.offsetHeight;
      const limit = window.innerHeight - el.offsetHeight - margin;
      el.style.left = left + 'px';
      el.style.top = Math.max(margin, below <= limit ? below : above >= margin ? above : limit) + 'px';
    };
    reposition();
    const observer = new ResizeObserver(reposition);
    observer.observe(el);
    window.addEventListener('resize', reposition);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', reposition);
    };
  }, [anchorRect, menuWidth]);

  const menu = (
    <div ref={menuRef} className="popup fixed z-[1000] overflow-auto text-sm"
      style={{ width: menuWidth, maxHeight: 'calc(100vh - 16px)', display: anchorRect ? undefined : 'none' }}
      onKeyDown={e => {
        if (e.key !== 'Escape' || showRemoveDialog) return;
        e.stopPropagation();
        if (showNewCategoryInput) setShowNewCategoryInput(false);
        else if (page !== 'main') back();
        else onClose();
      }}>
      {page !== 'main' && (
        <div className="flex h-10 items-center border-b border-line pr-4">
          <button className="flex h-full flex-1 items-center gap-2 pl-4 font-medium hover:text-dim" onClick={back} title="Back">
            <ChevronLeft className="h-4 w-4" /> {page === 'edit' ? 'Edit sound' : 'Categories'}
          </button>
          {page === 'categories' ? (
            <span className="text-xs text-dim">{current.length} selected</span>
          ) : (
            <button className="rounded px-1 py-0.5 text-xs font-medium hover:bg-control disabled:text-dim"
              onClick={dirty ? saveEdits : onClose}>{dirty ? 'Save' : 'Done'}</button>
          )}
        </div>
      )}
      {page === 'categories' && (
        <div className="py-1">
          <div className="max-h-56 overflow-auto">
            {availableCategories.filter(c => c !== 'Uncategorized').map(category => {
              const checked = current.includes(category);
              return (
                <button key={category} role="checkbox" aria-checked={checked} className={row}
                  onClick={() => onSetCategories(sound.id, checked
                    ? current.filter(c => c !== category)
                    : [...current, category])}>
                  <Folder className="h-4 w-4 shrink-0 text-dim" />
                  <span className="truncate" title={category}>{category}</span>
                  {checked && <Check className="ml-auto h-4 w-4 shrink-0" />}
                </button>
              );
            })}
          </div>
          <div className="mt-1 border-t border-line pt-1">
            {showNewCategoryInput ? (
              <form className="flex h-9 items-center gap-2 px-4" onSubmit={e => {
                e.preventDefault();
                const name = newCategoryName.trim();
                if (!name) return;
                onSetCategories(sound.id, Array.from(new Set([...current, name])));
                setShowNewCategoryInput(false);
              }}>
                <input autoFocus className="min-w-0 flex-1 bg-transparent placeholder-dim" aria-label="New category"
                  placeholder="Category name" value={newCategoryName} onChange={e => setNewCategoryName(e.target.value)} />
                <button type="submit" aria-label="Add category" disabled={!newCategoryName.trim()} className="disabled:text-dim"><Check size={16} /></button>
                <button type="button" aria-label="Cancel" onClick={() => setShowNewCategoryInput(false)}><X size={16} /></button>
              </form>
            ) : (
              <button className={row} onClick={() => { setNewCategoryName(''); setShowNewCategoryInput(true); }}>
                <Plus size={16} /> New category
              </button>
            )}
          </div>
        </div>
      )}
      {page === 'edit' && (
        <div className="py-1">
          <div className="px-4 pb-2">
            <div className="flex h-9 items-center gap-2">
              <Clock size={16} /> Start position
              <div className="ml-auto flex items-center gap-1 text-xs tabular-nums">
                {seconds === null ? (
                  <button title="Edit seconds" className="rounded bg-control px-1.5 py-0.5 hover:bg-control-hover"
                    onClick={() => setSeconds(String(startPosition))}>
                    {formatTime(startPosition)}{startPosition % 1 !== 0 && startPosition.toFixed(1).slice(-2)}
                  </button>
                ) : (
                  <input autoFocus aria-label="Start in seconds" inputMode="decimal" value={seconds}
                    className="w-12 rounded bg-control px-1 py-0.5 text-right" onFocus={e => e.target.select()}
                    onBlur={() => setSeconds(null)} onKeyDown={e => { if (e.key === 'Enter') e.currentTarget.blur(); }}
                    onChange={e => {
                      const raw = e.target.value;
                      if (!/^\d*\.?\d*$/.test(raw)) return;
                      setSeconds(raw);
                      if (Number.isFinite(Number(raw))) setStartPosition(Math.min(duration || Infinity, Number(raw)));
                    }} />
                )}
                <span className="text-dim">{seconds !== null ? 'sec' : duration > 0 ? '/ ' + formatTime(duration) : ''}</span>
              </div>
            </div>
            {duration > 0 && <input aria-label="Start position" type="range" min={0} max={duration} step={0.1}
              className="my-1.5 block w-full" style={{ backgroundImage: `linear-gradient(to right, #eef0f4 ${100 * startPosition / duration}%, transparent 0)` }}
              value={startPosition} onChange={e => setStartPosition(Number(e.target.value))} />}
          </div>
          <label className={row}>
            <Type className="h-4 w-4 shrink-0" /> Name
            <input className="min-w-0 flex-1 truncate bg-transparent text-right text-xs text-dim placeholder-dim focus:text-fg"
              aria-label="Display name" value={displayName} placeholder={sound.name} title={displayName || sound.name}
              onChange={e => setDisplayName(e.target.value)} onKeyDown={e => { if (e.key === 'Enter') saveEdits(); }} />
          </label>
          <div className="mt-1 border-t border-line pt-1">
            {copyState === 'manual' ? (
              <input readOnly autoFocus aria-label="Sound ID" className="h-9 w-full bg-transparent px-4 text-xs" value={sound.id} onFocus={e => e.target.select()} />
            ) : (
              <button className={row + ' text-dim hover:text-fg'} onClick={async () => {
                try {
                  await navigator.clipboard.writeText(sound.id);
                  setCopyState('copied');
                } catch { setCopyState('manual'); }
              }}>
                {copyState === 'copied' ? <Check size={16} /> : <Copy size={16} />}
                {copyState === 'copied' ? 'Copied' : 'Copy sound ID'}
              </button>
            )}
          </div>
        </div>
      )}
      {page === 'main' && (
        <div className="py-1">
          <div className={row}>
            <Keyboard className="h-4 w-4 shrink-0" /> Hotkey
            <HotkeyInput compact value={sound.hotkey} onChange={key => onSetHotkey(sound.id, key)} />
          </div>
          {sound.hotkey?.problem && <p role="alert" className="px-4 text-xs text-danger-text">{sound.hotkey.problem}</p>}
          <div className="mb-1 flex h-9 items-center border-b border-line px-4">
            <VolumeSlider value={sound.volume} onChange={v => onVolumeChange(sound.id, v)} />
          </div>
          <button className={row} onClick={() => { onPlayLocal(sound.id); onClose(); }}>
            <Headphones size={16} /> Play local only
          </button>
          <button className={row} onClick={() => setPage('categories')}>
            <Folder className="h-4 w-4 shrink-0" /> Categories
            <span className="ml-auto truncate text-xs text-dim" title={current.join(', ')}>{summary}</span>
            <ChevronRight className="h-4 w-4 shrink-0 text-dim" />
          </button>
          <button className={row} onClick={() => setPage('edit')}>
            <Pencil size={16} /> Edit sound
            <ChevronRight className="ml-auto h-4 w-4 text-dim" />
          </button>
          <div className="mt-1 border-t border-line pt-1">
            <button className={row + ' text-danger-text'} onClick={() => setShowRemoveDialog(true)}>
              <Trash2 size={16} /> Remove
            </button>
          </div>
        </div>
      )}

      {showRemoveDialog && ReactDOM.createPortal(
        <div className="fixed inset-0 z-[2000] flex items-center justify-center">
          <div className="absolute inset-0 bg-black/60" onClick={(e) => { e.stopPropagation(); setShowRemoveDialog(false); }} />
          <div className="popup relative max-w-sm w-full mx-4 p-4 space-y-3">
            <div className="text-sm text-fg">Remove "{sound.name}"?</div>
            <div className="space-y-2">
              <button
                onClick={async (e) => { e.stopPropagation(); console.log('[SoundCardMenu] Confirm remove (keep file)', { id: sound.id }); await onRemove(sound.id, false); setShowRemoveDialog(false); onClose(); }}
                className="btn w-full"
              >
                Remove from Midah (keep file)
              </button>
              <button
                onClick={async (e) => { e.stopPropagation(); console.log('[SoundCardMenu] Confirm remove (delete file)', { id: sound.id }); await onRemove(sound.id, true); setShowRemoveDialog(false); onClose(); }}
                className="btn btn-danger w-full"
              >
                Delete file from disk
              </button>
              <button
                onClick={(e) => { e.stopPropagation(); setShowRemoveDialog(false); }}
                className="btn w-full"
              >
                Cancel
              </button>
            </div>
          </div>
        </div>,
        document.body
      )}

    </div>
  );

  return ReactDOM.createPortal(menu, document.body);
}; 