import type { ComponentProps, CSSProperties } from 'react';
import { SidebarInset } from '@/components/ui/sidebar';
import { useSidePanelState } from '@/lib/side-panel-context';
import { cn } from '@/lib/utils';

/**
 * The page's inset, moved aside while a side panel is open on a wide window. On a narrow
 * one the panel covers the page.
 */
export function SidePanelInset({ className, style, ...props }: ComponentProps<typeof SidebarInset>) {
  const panel = useSidePanelState();
  const width = panel?.width;
  return (
    <SidebarInset
      {...props}
      style={{ ...style, ...(width ? ({ '--side-panel-margin': `calc(${width} + 0.5rem)` } as CSSProperties) : {}) }}
      className={cn(
        className,
        // Important: the inset's own margin comes from a more specific selector.
        width && 'md:mr-(--side-panel-margin)!',
        panel?.resizing
          ? 'transition-none'
          : 'transition-[margin-right] duration-[1200ms] ease-in-out motion-reduce:transition-none',
      )}
    />
  );
}
