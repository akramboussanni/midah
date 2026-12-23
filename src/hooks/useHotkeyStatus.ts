import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Hotkey, HotkeyStatus } from '../types';

export const useHotkeyStatus = () => {
  const [status, setStatus] = useState<HotkeyStatus | null>(null);

  useEffect(() => {
    const un = listen<HotkeyStatus>('hotkey-status', e => setStatus(e.payload));
    invoke<HotkeyStatus>('get_hotkey_status').then(setStatus).catch(() => {});
    return () => {
      un.then(f => f());
    };
  }, []);

  /** The hotkey as it really is: once the desktop knows it, the desktop decides the key. */
  const shown = (bindingId: string, hotkey?: Hotkey): Hotkey | undefined => {
    const trigger = status?.backend === 'portal' && !status.waiting ? status.triggers[bindingId] : undefined;
    if (!hotkey || trigger === undefined) return hotkey;
    return {
      key: trigger,
      modifiers: { ctrl: false, alt: false, shift: false, meta: false },
      system: true,
      locked: !status?.canSet,
      problem: status?.rejected[bindingId],
    };
  };

  /** What to say under a hotkey, if anything. `hotkey` is what `shown` returned. */
  const note = (hotkey?: Hotkey): string | null => {
    if (!hotkey?.system) return null;
    if (hotkey.problem) return hotkey.problem;
    if (!hotkey.key && !hotkey.locked) return 'Not active. Click and press a key';
    if (!hotkey.key) return status?.canConfigure ? 'Not active. Click to pick a key in your system settings' : "Not active. Pick a key in your desktop's shortcut settings";
    if (!hotkey.key.includes('+') && !/^F\d+$/.test(hotkey.key)) return "This key won't do anything else while Midah is open";
    return null;
  };

  return { status, shown, note };
};
