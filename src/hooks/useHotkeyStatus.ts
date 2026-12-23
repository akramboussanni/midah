import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Hotkey, HotkeyStatus } from '../types';

const plain = (s: string) =>
  s.toLowerCase().replace(/control/g, 'ctrl').replace(/\s/g, '').split('+').sort().join('+');

export const useHotkeyStatus = () => {
  const [status, setStatus] = useState<HotkeyStatus | null>(null);

  useEffect(() => {
    const un = listen<HotkeyStatus>('hotkey-status', e => setStatus(e.payload));
    invoke<HotkeyStatus>('get_hotkey_status').then(setStatus).catch(() => {});
    return () => {
      un.then(f => f());
    };
  }, []);

  /** What to say under a hotkey when it isn't simply working as shown. */
  const problem = (bindingId: string, hotkey?: Hotkey): string | null => {
    if (!hotkey || status?.backend !== 'portal' || status.waiting) return null;
    const trigger = status.triggers[bindingId];
    if (trigger === undefined) return "Your desktop can't use this key, so pick another";
    if (!trigger) return 'Not active: it was declined, or another app uses this key';
    const m = hotkey.modifiers;
    // KDE calls Shift+1 just "!".
    const symbol = /^[^a-z0-9]$/i.test(hotkey.key) && !/shift/i.test(trigger);
    const shown = [m.ctrl && 'ctrl', m.alt && 'alt', m.shift && !symbol && 'shift', m.meta && 'meta', hotkey.key.replace(/^Num(\d)$/i, 'num+$1')];
    // Only a changed key matters; names of special keys differ between desktops.
    const last = trigger.split('+').pop() ?? '';
    if (last.length === 1 && plain(shown.filter(Boolean).join('+')) !== plain(trigger)) {
      return `Changed to ${trigger} in your system settings`;
    }
    return null;
  };

  return { status, problem };
};
