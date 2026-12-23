import { ReactNode } from 'react';

/** Building blocks for the settings pages: a titled group of rows, each a label and a control. */
export const Group = ({ title, children }: { title: string; children: ReactNode }) => (
  <section>
    <h3 className="mb-2 text-base font-medium">{title}</h3>
    <div className="divide-y divide-line rounded-lg border border-line bg-sunken">{children}</div>
  </section>
);

export const Row = ({ label, hint, children }: { label: string; hint?: ReactNode; children?: ReactNode }) => (
  <div className="flex min-h-[3.5rem] items-center justify-between gap-6 px-4 py-2">
    <div className="min-w-0">
      <p className="truncate text-sm" title={label}>{label}</p>
      {hint && <p className="text-xs text-dim">{hint}</p>}
    </div>
    {children && <div className="flex flex-shrink-0 items-center gap-2">{children}</div>}
  </div>
);

interface SwitchProps {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}

export const Switch = ({ label, checked, disabled, onChange }: SwitchProps) => (
  <button
    type="button"
    role="switch"
    aria-label={label}
    aria-checked={checked}
    disabled={disabled}
    onClick={() => onChange(!checked)}
    className={`relative h-5 w-9 flex-shrink-0 rounded-full transition-colors disabled:opacity-50 ${checked ? 'bg-fg' : 'bg-control-hover'}`}
  >
    <span className={`absolute top-0.5 h-4 w-4 rounded-full transition-all ${checked ? 'left-[18px] bg-page' : 'left-0.5 bg-fg'}`} />
  </button>
);

export const VolumeRow = ({ label, value, onChange }: { label: string; value: number; onChange: (v: number) => void }) => (
  <Row label={label}>
    <div className="flex w-80 items-center gap-3">
      <input
        type="range"
        aria-label={label}
        min={0}
        max={1}
        step={0.01}
        value={value}
        onChange={e => onChange(parseFloat(e.target.value))}
        className="min-w-0 flex-1"
      />
      <span className="w-9 text-right text-xs text-dim">{Math.round(value * 100)}%</span>
    </div>
  </Row>
);
