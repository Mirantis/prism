import { createContext, useContext, useMemo, useState, type ReactNode } from 'react';

/**
 * The panel a page opens at the right edge of the window, such as the chat's computer. The
 * root layout moves its header and page aside by the panel's width, so the two sit side by
 * side. The setters have a context of their own, so a panel that reports its width does not
 * render the page that opened it again.
 */
interface SidePanelState {
  /** A CSS width, or null while no panel is open. */
  width: string | null;
  /** True while the reader drags the panel's edge, when the layout follows without easing. */
  resizing: boolean;
}

interface SidePanelSetters {
  setWidth: (width: string | null) => void;
  setResizing: (resizing: boolean) => void;
}

/** How long a side panel takes to slide in or out, and the layout to move aside for it. */
export const SIDE_PANEL_TRANSITION_MS = 1200;

const SidePanelStateContext = createContext<SidePanelState | null>(null);
const SidePanelSettersContext = createContext<SidePanelSetters | null>(null);

export function SidePanelProvider({ children }: { children: ReactNode }) {
  const [width, setWidth] = useState<string | null>(null);
  const [resizing, setResizing] = useState(false);
  const state = useMemo(() => ({ width, resizing }), [width, resizing]);
  const setters = useMemo(() => ({ setWidth, setResizing }), []);
  return (
    <SidePanelSettersContext.Provider value={setters}>
      <SidePanelStateContext.Provider value={state}>{children}</SidePanelStateContext.Provider>
    </SidePanelSettersContext.Provider>
  );
}

/** The panel's width and resizing, or null outside a provider. */
export function useSidePanelState(): SidePanelState | null {
  return useContext(SidePanelStateContext);
}

/** How a panel reports its width, or null outside a provider, where there is no layout to move. */
export function useSidePanelSetters(): SidePanelSetters | null {
  return useContext(SidePanelSettersContext);
}
