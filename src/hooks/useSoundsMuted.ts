import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

/** Whether the system's volume mixer has Midah muted, so the mic gets silence. */
export const useSoundsMuted = () => {
  const [muted, setMuted] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const check = () => {
      invoke<boolean>('get_sounds_muted').then(setMuted).catch(() => {});
    };
    const un = listen<boolean>('sounds-muted', e => setMuted(e.payload));
    check();
    // The mixer is another window, so coming back is when it may have changed.
    window.addEventListener('focus', check);
    return () => {
      window.removeEventListener('focus', check);
      un.then(f => f());
    };
  }, []);

  const unmute = async () => {
    setError(null);
    try {
      const still = await invoke<boolean>('unmute_sounds');
      setMuted(still);
      if (still) setError("That didn't work. Unmute Midah in your system's volume settings.");
    } catch (e) {
      setError(String(e));
    }
  };

  return { muted, error, unmute };
};
