import { useComputers } from './use-computers';
import type { ComputerSummary } from '@/types';

/** The computer a conversation is working on now, or undefined while it holds none. */
export function useOwnedComputer(threadId: string | undefined): ComputerSummary | undefined {
  const { data: computers } = useComputers();
  if (!threadId) return undefined;
  return computers?.find((computer) => computer.owner?.threadId === threadId);
}
