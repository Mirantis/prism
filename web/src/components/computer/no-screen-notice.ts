import type { ComputerStatus } from '@/types';

/**
 * What a computer's screen says while it cannot send a picture: a remote computer can be
 * offline, or connected without the permission to record its screen.
 */
export function noScreenNotice(state: ComputerStatus | null): { title: string; detail: string } | undefined {
  if (state?.screen !== false) return undefined;
  if (state.connection === 'connected') {
    return { title: 'Screen not shared', detail: 'Allow the computer client to record the screen.' };
  }
  return { title: 'Not connected', detail: 'Start the computer client. Its screen appears here when it connects.' };
}
