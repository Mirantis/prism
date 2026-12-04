import { runtimeApi } from '@/api/runtime-client';
import { ApiError } from '@/api/errors';
import type { ExtensionCommand } from '@/types';
import type { SlashCommand } from './types';

/**
 * An extension's command in the chat. The extension answers with a reply, or starts a turn that streams over the socket.
 * A blank reply shows nothing, since the command posted to the conversation itself.
 */
export function extensionSlashCommand(command: ExtensionCommand): SlashCommand {
  const name = `/${command.name}`;
  return {
    name,
    description: command.argumentHint ? `${command.description} (${name} ${command.argumentHint})` : command.description,
    run: async (ctx) => {
      try {
        const result = await runtimeApi.runExtensionCommand(command.name, ctx.rawArgs, ctx.threadId);
        return result.kind === 'reply' && result.text.trim() ? result.text : '';
      } catch (err) {
        if (err instanceof ApiError) return err.message;
        throw err;
      }
    },
  };
}
