import { useState } from 'react';
import { MicStatus } from '../types';
import { Select } from './Select';
import { Group, Row, Switch, VolumeRow } from './Settings';

interface MicSettingsProps {
  status: MicStatus | null;
  busy: boolean;
  error: string | null;
  micVolume: number;
  onMicVolumeChange: (v: number) => void;
  onEnable: (deviceId: string) => void;
  onDisable: (deviceId: string) => void;
}

export const MicSettings = ({ status, busy, error, micVolume, onMicVolumeChange, onEnable, onDisable }: MicSettingsProps) => {
  const [picked, setPicked] = useState('');
  const isWindows = status?.platform === 'windows';
  const devices = status?.devices ?? [];
  const wrapped = devices.find(d => d.enabled);
  const selected = devices.find(d => d.id === picked)?.id || wrapped?.id || devices.find(d => d.is_default)?.id || devices[0]?.id || '';
  const enabled = !!devices.find(d => d.id === selected)?.enabled;

  if (!status || !status.supported) {
    return (
      <Group title="Microphone">
        <Row label={status ? "Sounds can't reach your mic" : 'Checking your microphone…'} hint={status?.message} />
      </Group>
    );
  }

  const pick = (id: string) => {
    setPicked(id);
    // Windows asks for permission per mic, so there it waits for the switch.
    if (!isWindows && status.active) onEnable(id);
  };

  const hint = busy
    ? 'Setting up…'
    : enabled
    ? isWindows || status.mode === 'filter'
      ? 'Apps using this mic hear your sounds'
      : 'Apps hear them through "Midah Microphone"'
    : isWindows
    ? 'Approve the Windows admin prompt to install the mic effect. Audio may briefly cut out.'
    : 'Only you hear your sounds';

  return (
    <Group title="Microphone">
      {isWindows && !status.active && (
        <p className="px-4 py-3 text-sm">
          {selected ? 'Choose the same microphone you use in your call or game, then click Enable mic.'
            : 'Connect a microphone, then reopen Settings to set it up.'}
        </p>
      )}
      <Row label="Your microphone">
        <Select
          label="Your microphone"
          value={selected}
          options={devices.map(d => ({ value: d.id, label: `${d.label}${d.is_default ? ' (default)' : ''}` }))}
          onChange={pick}
        />
      </Row>
      <Row label="Play sounds into your mic" hint={hint}>
        {isWindows && !enabled ? (
          <button className="btn btn-light" disabled={busy || !selected} onClick={() => onEnable(selected)}>
            {busy ? 'Setting up…' : 'Enable mic'}
          </button>
        ) : (
          <Switch
            label="Play sounds into your mic"
            checked={enabled}
            disabled={busy || !selected}
            onChange={on => (on ? onEnable(selected) : onDisable(selected))}
          />
        )}
      </Row>
      {status.active && status.message && (
        <div className="flex items-center justify-between gap-6 px-4 py-3">
          <div className="min-w-0 text-sm">
            <p className="text-danger-text">Midah couldn't add itself to your own mic, so it made a separate one.</p>
            <p>In apps where you picked a mic by name, switch to "Midah Microphone".</p>
            <p className="mt-1 break-words text-xs text-dim">Reason: {status.message}</p>
          </div>
          <button disabled={busy} onClick={() => onEnable(selected)} className="btn flex-shrink-0">Try again</button>
        </div>
      )}
      {error && <p role="alert" className="error-text whitespace-pre-wrap px-4 py-3">{error}</p>}
      <VolumeRow label="Sound volume in your mic" value={micVolume} onChange={onMicVolumeChange} />
    </Group>
  );
};
