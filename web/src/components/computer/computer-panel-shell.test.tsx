// @vitest-environment jsdom
import { act, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SidePanelProvider, useSidePanelState } from '@/lib/side-panel-context';
import { SHOW_COMPUTER_LABEL } from './computer-header-button';
import { ComputerPanelShell } from './computer-panel-shell';

const observed: Array<() => void> = [];

function PageMargin() {
  return <output aria-label="Page margin">{useSidePanelState()?.width ?? 'none'}</output>;
}

function Shell({ open, width = null }: { open: boolean; width?: number | null }) {
  return (
    <ComputerPanelShell
      open={open}
      width={width}
      onWidthChange={vi.fn()}
      label="Computer panel"
      title="Computer"
      detail="Live"
      tone="primary"
      onClose={vi.fn()}
      focusOnOpen
    >
      Screen
    </ComputerPanelShell>
  );
}

function setWindowWidth(width: number) {
  Object.defineProperty(window, 'innerWidth', { configurable: true, value: width });
}

describe('computer panel shell', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    observed.length = 0;
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(callback: () => void) {
          observed.push(callback);
        }
        observe() {}
        disconnect() {}
      },
    );
    setWindowWidth(1440);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('moves the page aside by the width the panel is drawn at, and back when it closes', () => {
    const view = render(
      <SidePanelProvider>
        <PageMargin />
        <Shell open />
      </SidePanelProvider>,
    );
    const panel = screen.getByLabelText('Computer panel');
    expect(panel.style.maxWidth).toBe('1120px');
    vi.spyOn(panel, 'getBoundingClientRect').mockReturnValue({ width: 720 } as DOMRect);
    act(() => observed.forEach((callback) => callback()));
    expect(screen.getByLabelText('Page margin').textContent).toBe('720px');

    view.rerender(
      <SidePanelProvider>
        <PageMargin />
        <Shell open={false} />
      </SidePanelProvider>,
    );
    expect(screen.getByLabelText('Page margin').textContent).toBe('none');
  });

  it('covers a window with no room for the chat beside it', () => {
    setWindowWidth(375);
    render(
      <SidePanelProvider>
        <PageMargin />
        <Shell open width={500} />
      </SidePanelProvider>,
    );
    const panel = screen.getByLabelText('Computer panel');
    expect(panel.getAttribute('data-cover')).toBe('true');
    expect(panel.style.width).toBe('100vw');
    expect(screen.queryByRole('button', { name: 'Resize computer panel' })).toBeNull();
    act(() => observed.forEach((callback) => callback()));
    expect(screen.getByLabelText('Page margin').textContent).toBe('none');
  });

  it('takes a covered page out of the tab order, and gives focus back when it closes', () => {
    setWindowWidth(375);
    const page = (open: boolean) => (
      <div data-slot="sidebar-wrapper">
        <textarea aria-label="Message" />
        <ComputerPanelShell
          open={open}
          width={null}
          onWidthChange={vi.fn()}
          label="Computer help panel"
          title="Computer"
          detail="Help"
          tone="warning"
          onClose={vi.fn()}
        >
          Screen
        </ComputerPanelShell>
      </div>
    );
    const view = render(page(false));
    screen.getByLabelText('Message').focus();
    view.rerender(page(true));
    const wrapper = screen.getByLabelText('Message').parentElement!;
    expect(wrapper.hasAttribute('inert')).toBe(true);
    expect(document.activeElement).toBe(screen.getByLabelText('Computer help panel'));

    view.rerender(page(false));
    expect(wrapper.hasAttribute('inert')).toBe(false);
    act(() => vi.runAllTimers());
    expect(document.activeElement).toBe(screen.getByLabelText('Message'));
  });

  it('keeps focus in an open panel when the window widens out of cover', () => {
    setWindowWidth(375);
    const page = (open: boolean) => (
      <div data-slot="sidebar-wrapper">
        <textarea aria-label="Message" />
        <ComputerPanelShell
          open={open}
          width={null}
          onWidthChange={vi.fn()}
          label="Computer help panel"
          title="Computer"
          detail="Help"
          tone="warning"
          onClose={vi.fn()}
        >
          Screen
        </ComputerPanelShell>
      </div>
    );
    const view = render(page(false));
    screen.getByLabelText('Message').focus();
    view.rerender(page(true));
    const close = screen.getByRole('button', { name: 'Close computer panel' });
    close.focus();

    setWindowWidth(1440);
    act(() => window.dispatchEvent(new Event('resize')));
    act(() => vi.runAllTimers());
    expect(screen.getByLabelText('Message').parentElement!.hasAttribute('inert')).toBe(false);
    expect(document.activeElement).toBe(close);
  });

  it('leaves focus on the body when a panel that opened with nothing focused closes', () => {
    const page = (open: boolean) => (
      <>
        <button type="button" aria-label={SHOW_COMPUTER_LABEL} />
        <ComputerPanelShell
          open={open}
          width={null}
          onWidthChange={vi.fn()}
          label="Computer help panel"
          title="Computer"
          detail="Help"
          tone="warning"
          onClose={vi.fn()}
        >
          Screen
        </ComputerPanelShell>
      </>
    );
    const view = render(page(false));
    view.rerender(page(true));
    view.rerender(page(false));
    act(() => vi.runAllTimers());
    expect(document.activeElement).toBe(document.body);
  });

  it('gives focus back to the control that opened it', () => {
    const view = render(
      <>
        <button type="button">Open computer</button>
        <Shell open={false} />
      </>,
    );
    screen.getByRole('button', { name: 'Open computer' }).focus();
    view.rerender(
      <>
        <button type="button">Open computer</button>
        <Shell open />
      </>,
    );
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close computer panel' }));

    view.rerender(
      <>
        <button type="button">Open computer</button>
        <Shell open={false} />
      </>,
    );
    act(() => vi.runAllTimers());
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Open computer' }));
  });

  it('gives focus to the header button when the opener is disabled', () => {
    const page = (open: boolean, openerDisabled: boolean) => (
      <>
        <button type="button" disabled={openerDisabled}>
          Open computer
        </button>
        <button type="button" aria-label={SHOW_COMPUTER_LABEL} />
        <Shell open={open} />
      </>
    );
    const view = render(page(false, false));
    screen.getByRole('button', { name: 'Open computer' }).focus();
    view.rerender(page(true, true));
    view.rerender(page(false, true));
    act(() => vi.runAllTimers());
    expect(document.activeElement).toBe(screen.getByRole('button', { name: SHOW_COMPUTER_LABEL }));
  });

  it('gives focus to the header button when nothing had focus at open', () => {
    const page = (open: boolean) => (
      <>
        <button type="button" aria-label={SHOW_COMPUTER_LABEL} />
        <Shell open={open} />
      </>
    );
    const view = render(page(false));
    view.rerender(page(true));
    view.rerender(page(false));
    act(() => vi.runAllTimers());
    expect(document.activeElement).toBe(screen.getByRole('button', { name: SHOW_COMPUTER_LABEL }));
  });

  it('keeps focus that moved to a new panel before the timeout', () => {
    const view = render(
      <>
        <button type="button">Elsewhere</button>
        <Shell open />
      </>,
    );
    view.rerender(
      <>
        <button type="button">Elsewhere</button>
        <Shell open={false} />
      </>,
    );
    screen.getByRole('button', { name: 'Elsewhere' }).focus();
    act(() => vi.runAllTimers());
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Elsewhere' }));
  });
});
