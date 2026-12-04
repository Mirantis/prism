import { useRef, type KeyboardEvent } from 'react';
import { Check } from 'lucide-react';
import { cn } from '@/lib/utils';

const NEXT_KEYS = ['ArrowRight', 'ArrowDown'];
const PREVIOUS_KEYS = ['ArrowLeft', 'ArrowUp'];

/**
 * Options as one segmented control with radio-group keyboard behavior: one tab
 * stop, the arrow keys move to and choose the next option, Home and End the
 * first and the last.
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

  const choose = (next: T) => {
    buttons.current[next]?.focus();
    onChange(next);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const last = options.length - 1;
    // Step from the focused option, so the keys follow focus even before the
    // caller has moved `value`.
    const focused = options.findIndex((option) => buttons.current[option.value] === event.target);
    let target: number;
    if (NEXT_KEYS.includes(event.key)) target = focused === last ? 0 : focused + 1;
    else if (PREVIOUS_KEYS.includes(event.key)) target = focused === 0 ? last : focused - 1;
    else if (event.key === 'Home') target = 0;
    else if (event.key === 'End') target = last;
    else return;
    event.preventDefault();
    if (busy) return;
    choose(options[target].value);
  };

  return (
    <div
      role="radiogroup"
      aria-label={label}
      aria-busy={busy}
      onKeyDown={onKeyDown}
      className="inline-flex h-8 items-center gap-0.5 rounded-lg border border-control-border bg-secondary p-0.5 text-sm"
    >
      {options.map((option) => {
        const checked = value === option.value;
        return (
          <button
            key={option.value}
            ref={(el) => {
              buttons.current[option.value] = el;
            }}
            type="button"
            role="radio"
            aria-checked={checked}
            tabIndex={checked ? 0 : -1}
            aria-disabled={busy}
            onClick={() => {
              if (!busy) onChange(option.value);
            }}
            className={cn(
              'inline-flex h-full items-center gap-1 rounded-md border pr-2.5 pl-1.5 font-medium transition-colors',
              'focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:outline-1 focus-visible:outline-ring',
              'aria-disabled:pointer-events-none aria-disabled:opacity-50',
              checked
                ? 'border-control-border bg-card font-semibold text-foreground shadow-sm'
                : 'border-transparent text-muted-foreground hover:text-foreground',
            )}
          >
            {/* Every option holds the space, so the options keep their places when the choice moves. */}
            <Check aria-hidden className={cn('size-3.5 shrink-0', !checked && 'invisible')} />
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
