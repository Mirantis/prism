import { hashKey, type QueryClient } from '@tanstack/react-query';

/** The installed extensions (GET /agents/extensions). */
export const EXTENSIONS_QUERY_KEY = ['extensions'] as const;

/** The commands of the loaded, enabled extensions, which the chat's command popup offers. */
export const EXTENSION_COMMANDS_QUERY_KEY = ['extension-commands'] as const;

/** Every extension page the client has read, so a resync can read them all again. */
export const EXTENSION_PAGES_QUERY_KEY = ['extension-page'] as const;

/** One extension page, as `GET /agents/extensions/:id/pages/:page` draws it. */
export const extensionPageQueryKey = (extensionId: string, page: string) =>
  [...EXTENSION_PAGES_QUERY_KEY, extensionId, page] as const;

/**
 * Reads a page again when its extension says the page has new data. A read in flight
 * finishes, and the events that arrive during it start one more read after it, so a page
 * that gets new data faster than it draws still shows each finished read.
 */
export function pageRefresher(queryClient: QueryClient) {
  const waiting = new Set<string>();
  const refresh = (extensionId: string, page: string): void => {
    const queryKey = extensionPageQueryKey(extensionId, page);
    const key = hashKey(queryKey);
    if (waiting.has(key)) return;
    const reading = queryClient.isFetching({ queryKey, exact: true }) > 0;
    if (reading) waiting.add(key);
    void queryClient.invalidateQueries({ queryKey, exact: true }, { cancelRefetch: false }).then(() => {
      if (!reading) return;
      waiting.delete(key);
      refresh(extensionId, page);
    });
  };
  return refresh;
}

/** Reload the extension list and the chat's extension commands after an install or an uninstall. */
export function refreshExtensions(queryClient: QueryClient) {
  return Promise.all([
    queryClient.invalidateQueries({ queryKey: EXTENSIONS_QUERY_KEY }),
    queryClient.invalidateQueries({ queryKey: EXTENSION_COMMANDS_QUERY_KEY }),
  ]);
}
