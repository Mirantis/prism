import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { Monitor, X } from 'lucide-react';
import { SIDE_PANEL_TRANSITION_MS, useSidePanelSetters } from '@/lib/side-panel-context';
import { cn } from '@/lib/utils';
import { SHOW_COMPUTER_LABEL } from './computer-header-button';

const MIN_PANEL_WIDTH = 320;
/** How much of the window the chat keeps beside the panel, when the window has it. */
const MIN_CHAT_WIDTH = 320;

/** The space the page keeps between itself and the panel from `md` up, as `SidePanelInset` sets it. */
const PAGE_GAP_FROM_MD = 8;

/**
 * The widest the panel may be beside the page, which keeps `MIN_CHAT_WIDTH`. A window with no
 * room for both gets `cover`: the panel takes the whole window and the page stays where it is.
 */
function panelLimit(): { cover: boolean; maxWidth: number } {
  const page = document.querySelector('[data-slot="sidebar-inset"]');
  const gap = window.matchMedia?.('(min-width: 48rem)').matches ? PAGE_GAP_FROM_MD : 0;
  const room = window.innerWidth - (page ? page.getBoundingClientRect().left : 0) - gap;
  if (room < MIN_PANEL_WIDTH + MIN_CHAT_WIDTH) return { cover: true, maxWidth: window.innerWidth };
  return { cover: false, maxWidth: room - MIN_CHAT_WIDTH };
}

/**
 * Gives focus back to `opener`, or to the chat header's computer button while `opener` is
 * disabled, gone or inert. Focus moves only from `panel`, or from the body when `opener` is set.
 */
function returnFocus(opener: Element | null, panel: HTMLElement | null) {
  const lost = () => {
    const focused = document.activeElement;
    if (focused && panel?.contains(focused)) return true;
    return opener !== null && (!focused || focused === document.body);
  };
  if (!lost()) return;
  const focusable = (element: Element | null): element is HTMLElement =>
    element instanceof HTMLElement &&
    element.isConnected &&
    !element.matches(':disabled') &&
    !element.closest('[inert]');
  // The timeout runs after the render that closes the panel.
  window.setTimeout(() => {
    if (!lost()) return;
    const target = focusable(opener) ? opener : document.querySelector(`button[aria-label="${SHOW_COMPUTER_LABEL}"]`);
    if (focusable(target)) target.focus();
  });
}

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
  const resizeRef = useRef<{ startX: number; startWidth: number } | null>(null);
  const sidePanel = useSidePanelSetters();
  const [limit, setLimit] = useState(panelLimit);
  const [drawnWidth, setDrawnWidth] = useState<number | null>(null);

  // The limit follows the window and the sidebar. The page moves aside by the width the panel
  // is drawn at.
  useEffect(() => {
    const panel = panelRef.current;
    if (!panel) return;
    const updateLimit = () =>
      setLimit((current) => {
        const next = panelLimit();
        return next.cover === current.cover && next.maxWidth === current.maxWidth ? current : next;
      });
    const observer = new ResizeObserver(() => {
      updateLimit();
      setDrawnWidth(panel.getBoundingClientRect().width);
    });
    observer.observe(panel);
    const page = document.querySelector('[data-slot="sidebar-inset"]');
    if (page) observer.observe(page);
    window.addEventListener('resize', updateLimit);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', updateLimit);
    };
  }, []);
  useEffect(() => {
    if (!open || limit.cover || drawnWidth === null) return;
    sidePanel?.setWidth(`${drawnWidth}px`);
    return () => sidePanel?.setWidth(null);
  }, [drawnWidth, limit.cover, open, sidePanel]);

  // The panel keeps the control that had focus when it opened, and gives focus back to it when it
  // closes.
  useLayoutEffect(() => {
    if (!open) return;
    const opener = document.activeElement === document.body ? null : document.activeElement;
    const panel = panelRef.current;
    if (focusOnOpen) closeRef.current?.focus();
    return () => returnFocus(opener, panel);
  }, [focusOnOpen, open]);

  // A panel that covers the window takes the page out of the tab order, and focus moves to the
  // panel itself, where a key press does nothing.
  useLayoutEffect(() => {
    if (!open || !limit.cover) return;
    const panel = panelRef.current;
    if (!panel?.contains(document.activeElement)) panel?.focus();
    const page = document.querySelector('[data-slot="sidebar-wrapper"]');
    page?.setAttribute('inert', '');
    return () => page?.removeAttribute('inert');
  }, [limit.cover, open]);

  const clampWidth = (next: number) => Math.min(limit.maxWidth, Math.max(MIN_PANEL_WIDTH, next));

  const startResize = (event: PointerEvent<HTMLButtonElement>) => {
    const panel = panelRef.current;
    if (!panel) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    resizeRef.current = {
      startX: event.clientX,
      startWidth: panel.getBoundingClientRect().width,
    };
    onResizingChange?.(true);
  };

  const stopResize = () => {
    resizeRef.current = null;
    onResizingChange?.(false);
  };

  // A window that turns too narrow during a drag removes the resize handle, which ends the drag.
  useEffect(() => {
    if (!limit.cover || !resizeRef.current) return;
    resizeRef.current = null;
    onResizingChange?.(false);
  }, [limit.cover, onResizingChange]);

  const continueResize = (event: PointerEvent<HTMLButtonElement>) => {
    const resize = resizeRef.current;
    if (!resize) return;
    onWidthChange(clampWidth(resize.startWidth + resize.startX - event.clientX));
  };

  const resizeWithKeyboard = (direction: number) => {
    const panel = panelRef.current;
    if (!panel) return;
    onWidthChange(clampWidth(panel.offsetWidth + direction * 32));
  };

  return createPortal(
    <aside
      ref={panelRef}
      aria-label={label}
      tabIndex={-1}
      data-state={open ? 'open' : 'closed'}
      data-cover={limit.cover || undefined}
      style={{
        width: limit.cover ? '100vw' : (width ?? '50vw'),
        maxWidth: limit.maxWidth,
        transitionDuration: `${SIDE_PANEL_TRANSITION_MS}ms`,
      }}
      className={cn(
        'fixed inset-y-0 right-0 z-50 flex min-w-0 flex-col outline-none border-l bg-background shadow-2xl transition-transform ease-in-out motion-reduce:transition-none',
        !open && 'translate-x-full',
      )}
    >
      {!limit.cover && (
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
      )}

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
