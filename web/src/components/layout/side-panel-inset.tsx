import type { ComponentProps, CSSProperties } from 'react';
import { SidebarInset } from '@/components/ui/sidebar';
import { SIDE_PANEL_TRANSITION_MS, useSidePanelState } from '@/lib/side-panel-context';
import { cn } from '@/lib/utils';

/** The page's inset, moved aside while a side panel is open, so the two sit side by side. */
export function SidePanelInset({ className, style, ...props }: ComponentProps<typeof SidebarInset>) {
  const panel = useSidePanelState();
  const width = panel?.width;
  const margins = width
    ? ({
        // The chat keeps 20rem of the window, however wide the panel is dragged.
        '--side-panel-width': `max(0px, min(${width}, 100vw - 20rem))`,
        '--side-panel-gap-width': `max(0px, min(${width} + 0.5rem, 100vw - 20rem))`,
      } as CSSProperties)
    : {};
  return (
    <SidebarInset
      {...props}
      style={{ ...style, ...margins, transitionDuration: panel?.resizing ? '0ms' : `${SIDE_PANEL_TRANSITION_MS}ms` }}
      className={cn(
        className,
        // Important: from md up the inset's own margin comes from a more specific selector,
        // and there the panel keeps the same gap from the page as the window's edge does.
        width && 'mr-(--side-panel-width)! md:mr-(--side-panel-gap-width)!',
        'transition-[margin-right] ease-in-out motion-reduce:transition-none',
      )}
    />
  );
}
