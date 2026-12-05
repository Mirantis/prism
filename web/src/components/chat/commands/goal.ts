import { runtimeApi } from '@/api/runtime-client';
import { ApiError } from '@/api/errors';
import type { Goal } from '@/types';
import type { SlashCommand } from './types';

/** Reserved single-word /goal subcommands (everything else is an objective). */
const GOAL_SUBCOMMANDS = new Set(['status', 'list', 'stop', 'clear', 'cancel', 'off', 'pause', 'resume']);

/** Joins the lines of a goal's free text, so the text stays inside its one list item. */
function oneLine(text: string): string {
  return text.replace(/\s*[\r\n\u2028\u2029]\s*/g, ' ').trim();
}

/** Markdown list of a goal's current state; a plain newline would collapse in the chat. */
function formatGoal(g: Goal): string {
  const budget = g.tokenBudget != null ? `${g.tokensUsed}/${g.tokenBudget} tokens` : `${g.tokensUsed} tokens`;
  return [
    `- **Goal:** ${oneLine(g.objective)}`,
    `- **Status:** ${g.status}`,
    `- **Turns:** ${g.turnCount}/${g.maxTurns}`,
    `- **Tokens:** ${budget}`,
    ...(g.lastReason ? [`- **Last:** ${oneLine(g.lastReason)}`] : []),
  ].join('\n');
}

export const goalCommand: SlashCommand = {
  name: '/goal',
  description: 'Set or manage a background goal (/goal <objective> | status | stop | pause | resume | list)',
  run: async (ctx) => {
    // A single reserved word is a management subcommand; anything else (incl.
    // multi-word input that starts with a reserved word) is a new objective.
    const single = ctx.args.length === 1 ? ctx.args[0].toLowerCase() : null;
    const isManagement = ctx.args.length === 0 || (single !== null && GOAL_SUBCOMMANDS.has(single));

    try {
      if (single === 'list') {
        const goals = await runtimeApi.listGoals();
        if (goals.length === 0) return 'No goals yet.';
        const lines = goals.map(
          (g) => `${g.status === 'active' ? '▶ ' : ''}[${g.status}] ${oneLine(g.objective)} (${g.turnCount}/${g.maxTurns} turns)`,
        );
        // One goal is a one-line note, which the chat centers; a list marker there leaves a detached bullet.
        return lines.length === 1 ? lines[0] : lines.map((line) => `- ${line}`).join('\n');
      }

      if (isManagement) {
        if (!ctx.threadId) return 'No active conversation yet.';
        const current = await runtimeApi.getThreadGoal(ctx.threadId);

        // Status (no args or `status`).
        if (single === null || single === 'status') {
          return current ? formatGoal(current) : 'No active goal in this conversation.';
        }

        if (!current) return 'No active goal in this conversation.';
        if (single === 'pause') {
          const g = await runtimeApi.pauseGoal(current.id);
          return `Goal paused: "${g.objective}".`;
        }
        if (single === 'resume') {
          const g = await runtimeApi.resumeGoal(current.id);
          return `Goal resumed: "${g.objective}".`;
        }
        // stop / clear / cancel / off
        const g = await runtimeApi.stopGoal(current.id);
        return `Goal stopped: "${g.objective}".`;
      }

      // Otherwise: start a new goal with the full argument as the objective.
      if (!ctx.threadId) return 'Start a conversation before setting a goal.';
      const goal = await runtimeApi.createGoal({ threadId: ctx.threadId, objective: ctx.rawArgs });
      return `Goal set: "${goal.objective}". I'll keep working on it across up to ${goal.maxTurns} turns until it's done.`;
    } catch (err) {
      if (err instanceof ApiError) return err.message;
      throw err;
    }
  },
};
