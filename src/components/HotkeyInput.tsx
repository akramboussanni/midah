import React, { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Hotkey, Modifiers } from '../types';

function getModifiers(e: KeyboardEvent): Modifiers {
  return {
    ctrl: e.ctrlKey,
    alt: e.altKey,
    shift: e.shiftKey,
    meta: e.metaKey,
  };
}

function keyName(e: KeyboardEvent): string {
  const digit = /^Numpad(\d)$/.exec(e.code);
  // The numpad is its own set of keys.
  if (digit) return `Num${digit[1]}`;
  if (e.key === ' ') return 'Space';
  return e.key.length === 1 ? e.key.toUpperCase() : e.key;
}

function hotkeyToString(hotkey?: Hotkey): string {
  if (!hotkey) return '';
  const mods = [];
  if (hotkey.modifiers.ctrl) mods.push('Ctrl');
  if (hotkey.modifiers.alt) mods.push('Alt');
  if (hotkey.modifiers.shift) mods.push('Shift');
  if (hotkey.modifiers.meta) mods.push('Meta');
  if (hotkey.key) mods.push(hotkey.key);
  return mods.join('+');
}

interface HotkeyInputProps {
  compact?: boolean;
  value?: Hotkey;
  onChange: (hotkey: Hotkey) => void;
}

export const HotkeyInput: React.FC<HotkeyInputProps> = ({ value, onChange, compact }) => {
  const [hotkey, setHotkey] = useState<Hotkey | undefined>(value);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setHotkey(value);
  }, [value]);

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (compact && (e.key === 'Escape' || e.key === 'Tab')) return;
    e.preventDefault();
    if (e.key === 'Tab' || e.key === 'Shift' || e.key === 'Control' || e.key === 'Alt' || e.key === 'AltGraph' || e.key === 'Meta' || e.key === 'Dead') {
      return;
    }
    const key = keyName(e.nativeEvent);
    const modifiers = getModifiers(e.nativeEvent);
    const newHotkey: Hotkey = { key, modifiers };
    setHotkey(newHotkey);
    onChange(newHotkey);
  };

  const compactStyle = 'min-w-0 flex-1 cursor-pointer truncate bg-transparent text-right text-xs text-dim placeholder-dim focus:text-fg';
  if (value?.locked) {
    return (
      <button
        type="button"
        title="Change it in your system settings"
        onClick={() => invoke('open_hotkey_settings').catch(console.error)}
        className={compact ? compactStyle : "field w-full truncate text-left"}
      >
        {value.key || <span className="text-dim">No key</span>}
      </button>
    );
  }

  return (
    <input
      ref={inputRef}
      type="text"
      value={hotkeyToString(hotkey)}
      onKeyDown={handleKeyDown}
      onFocus={e => e.target.select()}
      readOnly
      aria-label="Hotkey"
      className={compact ? compactStyle : "field w-full cursor-pointer"}
      placeholder={compact ? "Press keys" : "Press a key combination"}
    />
  );
}; 