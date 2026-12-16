// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ComputerHeaderButton } from './computer-header-button';

const state = vi.hoisted(() => ({
  computers: undefined as { id: string; owner: { threadId?: string; mode: string } | null }[] | undefined,
}));
vi.mock('@/hooks/use-computers', () => ({ useComputers: () => ({ data: state.computers }) }));

describe('computer header button', () => {
  afterEach(() => cleanup());

  it('opens the computer this conversation is working on', () => {
    state.computers = [
      { id: 'local', owner: null },
      { id: 'remote-1', owner: { threadId: 'thread-1', mode: 'chat' } },
    ];
    const onOpen = vi.fn();
    render(<ComputerHeaderButton threadId="thread-1" blockedReason={null} onOpen={onOpen} />);
    fireEvent.click(screen.getByRole('button', { name: 'Show the computer' }));
    expect(onOpen).toHaveBeenCalledWith('remote-1');
  });

  it('opens the first computer the agent lists when the conversation holds none', () => {
    state.computers = [
      { id: 'local', owner: null },
      { id: 'remote-1', owner: null },
    ];
    const onOpen = vi.fn();
    render(<ComputerHeaderButton threadId="thread-1" blockedReason={null} onOpen={onOpen} />);
    fireEvent.click(screen.getByRole('button', { name: 'Show the computer' }));
    expect(onOpen).toHaveBeenCalledWith('local');
  });

  it('is disabled while help has the panel, and absent without a computer', () => {
    state.computers = [{ id: 'local', owner: null }];
    const view = render(<ComputerHeaderButton blockedReason="Computer help is open" onOpen={vi.fn()} />);
    expect((screen.getByRole('button', { name: 'Show the computer' }) as HTMLButtonElement).disabled).toBe(true);
    view.unmount();
    state.computers = [];
    render(<ComputerHeaderButton blockedReason={null} onOpen={vi.fn()} />);
    expect(screen.queryByRole('button', { name: 'Show the computer' })).toBeNull();
  });
});
