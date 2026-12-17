import { useCallback, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { computerAction, computerRequest } from '@/api/computer';
import type { ComputerHelp } from '@/types';

/**
 * Taking and handing back one computer's mouse and keyboard, and stopping the agent's task on
 * it, for the viewer `clientId`. A hand-back after a takeover that answered a help request
 * answers that request.
 */
export function useComputerControl(computerId: string, clientId: string | null) {
  const queryClient = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const controlHelpId = useRef<string | undefined>(undefined);

  const action = useCallback(
    async (name: 'control' | 'continue' | 'stop', helpId?: string) => {
      setBusy(true);
      setError(null);
      try {
        await computerAction(computerId, name, {
          clientId,
          ...(helpId ? { helpId } : {}),
        });
        if (name === 'control') controlHelpId.current = helpId;
        await queryClient.invalidateQueries({ queryKey: ['computer'] });
        return true;
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
        return false;
      } finally {
        setBusy(false);
      }
    },
    [clientId, computerId, queryClient],
  );

  /** Hand control back, answering the help request the takeover was for while it waits. */
  const handBack = useCallback(
    async (waiting: ComputerHelp[] = []) => {
      const currentHelp = waiting.find((item) => item.id === controlHelpId.current);
      if (!currentHelp) return action('continue');
      setBusy(true);
      setError(null);
      try {
        await computerRequest(`/help/${currentHelp.id}`, { action: 'continue', clientId });
        controlHelpId.current = undefined;
        await queryClient.invalidateQueries({ queryKey: ['computer'] });
        return true;
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
        return false;
      } finally {
        setBusy(false);
      }
    },
    [action, clientId, queryClient],
  );

  return { busy, error, action, handBack };
}
