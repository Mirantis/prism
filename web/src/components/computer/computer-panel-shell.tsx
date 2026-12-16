import { useEffect, useRef, type PointerEvent, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { Monitor, X } from 'lucide-react';
import { SIDE_PANEL_TRANSITION_MS } from '@/lib/side-panel-context';
import { cn } from '@/lib/utils';


const MIN_PANEL_WIDTH = 320;

/**
 * The panel a computer opens in beside the chat: it slides in from the right, the reader
 * drags or arrow-keys its left edge to resize it, and its header names what it shows.
 */
export function ComputerPanelShell({
  open,
  width,
  onWidthChange,
  onResizingChange,
  label,
  title,
  detail,
  tone,
  onClose,
  closeDisabled,
  focusOnOpen = false,
  children,
}: {
  open: boolean;
  /** Pixels, or null for half the window. */
  width: number | null;
  onWidthChange: (width: number) => void;
  onResizingChange?: (resizing: boolean) => void;
  label: string;
  title: string;
  detail: string;
  tone: 'warning' | 'primary';
  onClose: () => void;
  closeDisabled?: boolean;
  /** Move keyboard focus to the close button when the panel opens. */
  focusOnOpen?: boolean;
  children: ReactNode;
}) {
  const panelRef = useRef<HTMLElement | null>(null);
  const closeRef = useRef<HTMLButtonElement | null>(null);
  useEffect(() => {
    if (open && focusOnOpen) closeRef.current?.focus();
  }, [focusOnOpen, open]);
  const resizeRef = useRef<{ startX: number; startWidth: number; maxWidth: number } | null>(null);

  const startResize = (event: PointerEvent<HTMLButtonElement>) => {
    const panel = panelRef.current;
    if (!panel) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    resizeRef.current = {
      startX: event.clientX,
      startWidth: panel.getBoundingClientRect().width,
      maxWidth: window.innerWidth,
    };
    onResizingChange?.(true);
  };

  const stopResize = () => {
    resizeRef.current = null;
    onResizingChange?.(false);
  };

  const continueResize = (event: PointerEvent<HTMLButtonElement>) => {
    const resize = resizeRef.current;
    if (!resize) return;
    onWidthChange(
      Math.min(resize.maxWidth, Math.max(MIN_PANEL_WIDTH, resize.startWidth + resize.startX - event.clientX)),
    );
  };

  const resizeWithKeyboard = (direction: number) => {
    const panel = panelRef.current;
    if (!panel) return;
    onWidthChange(Math.min(window.innerWidth, Math.max(MIN_PANEL_WIDTH, panel.offsetWidth + direction * 32)));
  };

  return createPortal(
    <aside
      ref={panelRef}
      aria-label={label}
      data-state={open ? 'open' : 'closed'}
      style={{ width: width ?? '50vw', maxWidth: '100vw', transitionDuration: `${SIDE_PANEL_TRANSITION_MS}ms` }}
      className={cn(
        'fixed inset-y-0 right-0 z-50 flex min-w-0 flex-col border-l bg-background shadow-2xl transition-transform ease-in-out motion-reduce:transition-none',
        !open && 'translate-x-full',
      )}
    >
      <button
        type="button"
        aria-label="Resize computer panel"
        title="Drag to resize"
        onPointerDown={startResize}
        onPointerMove={continueResize}
        onPointerUp={stopResize}
        onPointerCancel={stopResize}
        onKeyDown={(event) => {
          if (event.key === 'ArrowLeft') resizeWithKeyboard(1);
          if (event.key === 'ArrowRight') resizeWithKeyboard(-1);
        }}
        className="group absolute inset-y-0 left-0 z-10 w-3 -translate-x-1/2 cursor-col-resize touch-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        <span className="absolute inset-y-0 left-1/2 w-px bg-border transition-colors group-hover:bg-primary" />
      </button>

      <header className="flex shrink-0 items-center gap-2 border-b px-4 py-3">
        <span
          className={cn(
            'flex size-8 items-center justify-center rounded-lg',
            tone === 'warning' ? 'bg-warning/10 text-warning' : 'bg-primary/10 text-primary',
          )}
        >
          <Monitor className="size-4" />
        </span>
        <div className="min-w-0">
          <h2 className="text-sm font-medium">{title}</h2>
          <p className="text-xs text-muted-foreground">{detail}</p>
        </div>
        <button
          ref={closeRef}
          type="button"
          aria-label="Close computer panel"
          title="Close"
          onClick={onClose}
          disabled={closeDisabled}
          className="ml-auto flex size-9 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <X className="size-4" />
        </button>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto p-4">{children}</div>
    </aside>,
    document.body,
  );
}
