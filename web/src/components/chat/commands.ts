/**
 * Slash-command registry for the web chat (barrel) — mirrors the TUI's
 * `cli/src/commands.ts`.
 *
 * Each command lives in its own file under ./commands/. This module assembles
 * them into the COMMANDS list and re-exports the shared types and parsing
 * helpers, so existing importers (ChatInput, AgentChat, CommandPopup, tests)
 * keep importing from './commands'.
 *
 * Commands are parsed and dispatched client-side; they never go to the agent as
 * chat text (the UI parses the command and calls a runtime REST endpoint). Each
 * command's `run` returns a short string shown back to the user as a synthetic
 * SYSTEM message, or '' to show nothing.
 */

import type { ExtensionCommand } from '@/types';
import type { SlashCommand } from './commands/types';
import { skillsCommand } from './commands/skills';
import { pluginsCommand } from './commands/plugins';
import { goalCommand } from './commands/goal';
import { compactCommand } from './commands/compact';
import { contextCommand } from './commands/context';
import { feedbackCommand } from './commands/feedback';
import { updateCommand } from './commands/update';
import { makeHelpCommand } from './commands/help';
import { extensionSlashCommand } from './commands/extension';

export type { CommandContext, CommandDialog, SlashCommand } from './commands/types';
export { parseCommandLine, isSlashMode } from './commands/parse';

const BUILT_INS: SlashCommand[] = [skillsCommand, pluginsCommand, goalCommand, compactCommand, contextCommand, updateCommand];

/** What the runtime offers that decides which built-ins the registry lists. */
export interface RegistryOptions {
  /** The runtime sends feedback to the Prism team. */
  feedback: boolean;
}

/** The built-in commands, `/help`, then the extensions' commands. `/help` lists the whole registry it is part of. */
function buildRegistry(extensionCommands: SlashCommand[], options: RegistryOptions): SlashCommand[] {
  const builtIns = options.feedback ? [...BUILT_INS, feedbackCommand] : BUILT_INS;
  const registry: SlashCommand[] = [...builtIns, makeHelpCommand(() => registry), ...extensionCommands];
  return registry;
}

export const COMMANDS: SlashCommand[] = buildRegistry([], { feedback: false });

/** The registry with the extensions' commands. An extension command with a built-in's name is left out. */
export function withExtensionCommands(
  extensionCommands: ExtensionCommand[],
  options: RegistryOptions = { feedback: false },
): SlashCommand[] {
  const builtIn = new Set(buildRegistry([], { feedback: true }).map((c) => c.name));
  return buildRegistry(extensionCommands.map(extensionSlashCommand).filter((c) => !builtIn.has(c.name)), options);
}

export function findExact(name: string, commands: SlashCommand[] = COMMANDS): SlashCommand | undefined {
  return commands.find((c) => c.name === name);
}

export function filterByPrefix(prefix: string, commands: SlashCommand[] = COMMANDS): SlashCommand[] {
  if (!prefix.startsWith('/')) return [];
  return commands.filter((c) => c.name.startsWith(prefix));
}
