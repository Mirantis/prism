import { runtimeApi } from '@/api/runtime-client';
import { ApiError } from '@/api/errors';
import type { SlashCommand } from './types';

export const contextCommand: SlashCommand = {
  name: '/context',
  description: 'Show what fills the context',
  run: async (ctx) => {
    if (!ctx.threadId) return 'No active conversation.';
    try {
      const breakdown = await runtimeApi.getContextBreakdown(ctx.threadId);
      ctx.openDialog({ kind: 'context', threadId: ctx.threadId, breakdown });
      return '';
    } catch (err) {
      if (err instanceof ApiError) return err.message;
      throw err;
    }
  },
};
