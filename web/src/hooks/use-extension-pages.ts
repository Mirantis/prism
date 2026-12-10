import { useQuery } from '@tanstack/react-query';
import { useParams } from '@tanstack/react-router';
import { runtimeApi } from '@/api/runtime-client';
import { EXTENSIONS_QUERY_KEY } from '@/lib/extensions';

/** A page a loaded extension draws, with the extension it belongs to. */
export interface ExtensionPageEntry {
  extensionId: string;
  extensionName: string;
  name: string;
  title: string;
}

/**
 * The pages of the loaded extensions, in the order the runtime lists the extensions. The
 * list reads again when the window gets focus back, which shows an install or a disable
 * made in the terminal or in another tab.
 */
export function useExtensionPages(): ExtensionPageEntry[] {
  const { data } = useQuery({
    queryKey: EXTENSIONS_QUERY_KEY,
    queryFn: () => runtimeApi.listExtensions(),
    refetchOnWindowFocus: true,
  });
  return (data ?? [])
    .filter((extension) => extension.status === 'loaded')
    .flatMap((extension) =>
      extension.pages.map((page) => ({
        extensionId: extension.id,
        extensionName: extension.name,
        name: page.name,
        title: page.title,
      })),
    );
}

/** The extension page on screen, or undefined on any other screen. */
export function useCurrentExtensionPage(): ExtensionPageEntry | undefined {
  const params = useParams({ strict: false }) as { extensionId?: string; page?: string };
  const pages = useExtensionPages();
  if (params.extensionId === undefined || params.page === undefined) return undefined;
  return pages.find((entry) => entry.extensionId === params.extensionId && entry.name === params.page);
}
