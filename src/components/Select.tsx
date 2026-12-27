import { KeyboardEvent, useEffect, useRef, useState } from 'react';
import { Check, ChevronDown } from 'lucide-react';

interface SelectProps {
  label: string;
  value: string;
  options: { value: string; label: string; hint?: string }[];
  onChange: (value: string) => void;
}

/** A dropdown drawn by Midah: on Linux the native one opens a system menu with its own font and colours. */
export const Select = ({ label, value, options, onChange }: SelectProps) => {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const selected = options.find(o => o.value === value);

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener('mousedown', close);
    return () => document.removeEventListener('mousedown', close);
  }, [open]);

  useEffect(() => {
    if (open) list.current?.children[active]?.scrollIntoView({ block: 'nearest' });
  }, [open, active]);

  const show = () => {
    setActive(Math.max(0, options.findIndex(o => o.value === value)));
    setOpen(true);
  };

  const pick = (i: number) => {
    setOpen(false);
    if (options[i] && options[i].value !== value) onChange(options[i].value);
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'Tab') return setOpen(false);
    if (!['ArrowDown', 'ArrowUp', 'Enter', ' ', 'Escape', 'Home', 'End'].includes(e.key)) return;
    e.preventDefault();
    if (e.key === 'Escape') setOpen(false);
    else if (!open) show();
    else if (e.key === 'ArrowDown') setActive(i => Math.min(i + 1, options.length - 1));
    else if (e.key === 'ArrowUp') setActive(i => Math.max(i - 1, 0));
    else if (e.key === 'Home') setActive(0);
    else if (e.key === 'End') setActive(options.length - 1);
    else pick(active);
  };

  return (
    <div ref={root} className="relative w-80 flex-shrink-0">
      <button
        type="button"
        role="combobox"
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        title={selected?.label}
        onClick={() => (open ? setOpen(false) : show())}
        onKeyDown={onKeyDown}
        className="field flex w-full items-center justify-between gap-2 text-left"
      >
        <span className="truncate">{selected?.label ?? 'None'}</span>
        <ChevronDown className="h-4 w-4 flex-shrink-0 text-dim" />
      </button>
      {open && (
        <ul
          ref={list}
          role="listbox"
          aria-label={label}
          className="absolute left-0 right-0 z-30 mt-1 max-h-64 overflow-y-auto popup py-1"
        >
          {options.map((o, i) => (
            <li
              key={o.value}
              role="option"
              aria-selected={o.value === value}
              onMouseEnter={() => setActive(i)}
              onClick={() => pick(i)}
              className={`flex cursor-pointer items-start justify-between gap-2 px-3 py-2 text-sm text-fg ${i === active ? 'bg-control' : ''}`}
            >
              <span className="min-w-0 break-words">
                {o.label}
                {o.hint && <span className="block text-xs text-dim">{o.hint}</span>}
              </span>
              {o.value === value && <Check className="mt-0.5 h-4 w-4 flex-shrink-0" />}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
};
