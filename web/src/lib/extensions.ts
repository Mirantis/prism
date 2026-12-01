import type { QueryClient } from '@tanstack/react-query';

/** The installed extensions (GET /agents/extensions). */
export const EXTENSIONS_QUERY_KEY = ['extensions'] as const;

/** The commands of the loaded, enabled extensions, which the chat's command popup offers. */
export const EXTENSION_COMMANDS_QUERY_KEY = ['extension-commands'] as const;

/** Reload the extension list and the chat's extension commands after an install or an uninstall. */
export function refreshExtensions(queryClient: QueryClient) {
  return Promise.all([
    queryClient.invalidateQueries({ queryKey: EXTENSIONS_QUERY_KEY }),
    queryClient.invalidateQueries({ queryKey: EXTENSION_COMMANDS_QUERY_KEY }),
  ]);
}
