import React, { useState } from 'react';
import { HotkeyInput } from './HotkeyInput';
import { Hotkey } from '../types';

interface HotkeySettingProps {
  soundId?: string;
  currentHotkey?: Hotkey;
  onHotkeyChange: (hotkey: Hotkey | null) => void;
}

export const HotkeySetting: React.FC<HotkeySettingProps> = ({
  soundId,
  currentHotkey,
  onHotkeyChange,
}) => {
  const [hotkey, setHotkey] = useState<Hotkey | undefined>(currentHotkey);


  const handleHotkeyChange = (newHotkey: Hotkey) => {
    setHotkey(newHotkey);
    onHotkeyChange(newHotkey);
  };

  const handleClearHotkey = () => {
    setHotkey(undefined);
    onHotkeyChange(null);
  };

  const isGlobalSetting = !soundId;

  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between">
        <label className="text-sm text-fg">
          {isGlobalSetting ? 'Stop all sounds' : 'Sound Hotkey'}
        </label>
        {hotkey && (
          <button
            type="button"
            onClick={handleClearHotkey}
            className="text-sm text-dim hover:text-danger-text"
          >
            Clear
          </button>
        )}
      </div>
      <HotkeyInput
        value={hotkey}
        onChange={handleHotkeyChange}
      />
    </div>
  );
}; 