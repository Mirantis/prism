import type { SlashCommand } from './types';

/**
 * `/help` lists the registry it belongs to. It reads the registry through the
 * getter at run() time, after the array is built, so help can live in its own
 * file without a circular import on the barrel. The output is a Markdown list,
 * because the chat collapses single newlines in a system message.
 */
export function makeHelpCommand(getCommands: () => SlashCommand[]): SlashCommand {
  return {
    name: '/help',
    description: 'List all commands',
    run: async () => getCommands().map((c) => `- **${c.name}** — ${c.description}`).join('\n'),
  };
}
