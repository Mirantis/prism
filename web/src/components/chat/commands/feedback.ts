import type { SlashCommand } from './types';

export const feedbackCommand: SlashCommand = {
  name: '/feedback',
  description: 'Send feedback to the Prism team or report a bug',
  run: async (ctx) => {
    ctx.openDialog({ kind: 'feedback' });
    return '';
  },
};
