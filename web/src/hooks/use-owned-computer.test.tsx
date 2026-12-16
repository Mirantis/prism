// @vitest-environment jsdom
import { renderHook } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { useOwnedComputer } from './use-owned-computer';

const computers = vi.hoisted(() => [
  { id: 'local', owner: { threadId: 'thread-1', mode: 'chat' } },
  { id: 'remote-1', owner: { threadId: 'thread-2', mode: 'goal' } },
  { id: 'remote-2', owner: null },
]);
vi.mock('./use-computers', () => ({ useComputers: () => ({ data: computers }) }));

describe('useOwnedComputer', () => {
  it('finds the computer a conversation holds, local or remote', () => {
    expect(renderHook(() => useOwnedComputer('thread-1')).result.current?.id).toBe('local');
    expect(renderHook(() => useOwnedComputer('thread-2')).result.current?.id).toBe('remote-1');
  });

  it('finds none for a conversation that holds no computer, or before there is a conversation', () => {
    expect(renderHook(() => useOwnedComputer('thread-3')).result.current).toBeUndefined();
    expect(renderHook(() => useOwnedComputer(undefined)).result.current).toBeUndefined();
  });
});

