import { useRef, type KeyboardEvent } from 'react';
import { cn } from '@/lib/utils';

const NEXT_KEYS = ['ArrowRight', 'ArrowDown'];
const PREVIOUS_KEYS = ['ArrowLeft', 'ArrowUp'];

/**
 * Options as one segmented control with radio-group keyboard behavior:
 * one tab stop, and the arrow keys move to and choose the next option.
 */
export function SegmentedControl<T extends string>({
  label,
  options,
  value,
  onChange,
  busy = false,
}: {
  label: string;
  options: readonly { value: T; label: string }[];
  value: T;
  onChange: (value: T) => void;
  /** Ignores input without disabling the buttons, so focus stays where it is. */
  busy?: boolean;
}) {
  const buttons = useRef<Partial<Record<T, HTMLButtonElement | null>>>({});

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = NEXT_KEYS.includes(event.key) ? 1 : PREVIOUS_KEYS.includes(event.key) ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    if (busy) return;
    // Step from the focused option, so the keys follow focus even before the
    // caller has moved `value`.
    const focused = options.findIndex((option) => buttons.current[option.value] === event.target);
    const next = options[(focused + step + options.length) % options.length].value;
    buttons.current[next]?.focus();
    onChange(next);
  };

  return (
    <div
      role="radiogroup"
      aria-label={label}
      aria-busy={busy}
      onKeyDown={onKeyDown}
      // The same track and raised option as `TabsList` / `TabsTrigger`, so the two controls read alike.
      className="inline-flex h-8 items-center rounded-lg bg-muted p-[3px] text-sm"
    >
      {options.map((option) => (
        <button
          key={option.value}
          ref={(el) => {
            buttons.current[option.value] = el;
          }}
          type="button"
          role="radio"
          aria-checked={value === option.value}
          tabIndex={value === option.value ? 0 : -1}
          aria-disabled={busy}
          onClick={() => {
            if (!busy) onChange(option.value);
          }}
          className={cn(
            'inline-flex h-[calc(100%-1px)] items-center rounded-md border border-transparent px-3 font-medium transition-all',
            'focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:outline-1 focus-visible:outline-ring',
            'aria-disabled:pointer-events-none aria-disabled:opacity-50',
            value === option.value
              ? 'bg-background text-foreground shadow-sm'
              : 'text-foreground/60 hover:text-foreground',
          )}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}
