import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { ComputerHelp, ComputerSummary } from '@/types';

const { listComputers, fetchComputerStatus } = vi.hoisted(() => ({
  listComputers: vi.fn(),
  fetchComputerStatus: vi.fn(),
}));
vi.mock('@/api/computer', () => ({ listComputers, fetchComputerStatus }));

const { computerLinkDestination } = await import('./computer-link');

const summary = (id: string, kind: ComputerSummary['kind']) => ({ id, kind }) as ComputerSummary;
const help = (over: Partial<ComputerHelp>): ComputerHelp => ({
  type: 'computer_help',
  id: 'help-1',
  reason: 'Sign in',
  status: 'waiting',
  ...over,
});

describe('computerLinkDestination', () => {
  beforeEach(() => {
    listComputers.mockResolvedValue({ computers: [summary('local', 'local'), summary('laptop', 'remote')] });
    fetchComputerStatus.mockImplementation(async (id: string) => ({
      help: id === 'laptop' ? [help({ computerId: 'laptop', threadId: 'thread-7' })] : [],
    }));
  });

  it('opens a help request in its conversation, whichever computer it is on', async () => {
    expect(await computerLinkDestination({ help: 'help-1' })).toEqual({
      threadId: 'thread-7',
      search: { help: 'help-1', computer: 'laptop' },
    });
  });

  it('opens a request with no web conversation beside the latest one', async () => {
    fetchComputerStatus.mockResolvedValue({ help: [help({})] });
    expect(await computerLinkDestination({ help: 'help-1' })).toEqual({
      search: { help: 'help-1', computer: 'local' },
    });
    fetchComputerStatus.mockResolvedValue({
      help: [help({ threadId: 'slack-thread', originChannel: 'slack' })],
    });
    expect(await computerLinkDestination({ help: 'help-1' })).toEqual({
      search: { help: 'help-1', computer: 'local' },
    });
  });

  it('opens the named computer for a request that is gone', async () => {
    expect(await computerLinkDestination({ help: 'help-9', computer: 'laptop' })).toEqual({
      search: { computer: 'laptop', notice: 'help-gone' },
    });
  });

  it('says a request that was answered is gone', async () => {
    fetchComputerStatus.mockResolvedValue({ help: [help({ threadId: 'thread-7', status: 'continued' })] });
    expect(await computerLinkDestination({ help: 'help-1' })).toEqual({
      search: { computer: 'local', notice: 'help-gone' },
    });
  });

  it('opens the named computer, else the agent’s own', async () => {
    expect(await computerLinkDestination({ computer: 'laptop' })).toEqual({ search: { computer: 'laptop' } });
    expect(await computerLinkDestination({ computer: 'gone' })).toEqual({ search: { computer: 'local' } });
    expect(await computerLinkDestination({})).toEqual({ search: { computer: 'local' } });
  });

  it('says the computer could not be reached when a read fails', async () => {
    fetchComputerStatus.mockImplementation(async (id: string) => {
      if (id === 'laptop') throw new Error('runtime restarting');
      return { help: [] };
    });
    expect(await computerLinkDestination({ help: 'help-1' })).toEqual({
      search: { computer: 'local', notice: 'unreachable' },
    });
    listComputers.mockRejectedValue(new Error('runtime restarting'));
    expect(await computerLinkDestination({ help: 'help-1' })).toEqual({ search: { notice: 'unreachable' } });
  });

  it('says there are no computers yet', async () => {
    listComputers.mockResolvedValue({ computers: [] });
    expect(await computerLinkDestination({ help: 'help-1' })).toEqual({ search: { notice: 'no-computers' } });
  });
});
