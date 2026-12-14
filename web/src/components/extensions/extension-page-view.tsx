import { useId, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { ApiError } from '@/api/errors';
import { runtimeApi } from '@/api/runtime-client';
import { Card } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { Page } from '@/components/layout/page';
import { PageHeader } from '@/components/layout/page-header';
import { UiElement, type UiScope } from '@/components/chat/generated-ui/ui-element';
import { useExtensionPages } from '@/hooks/use-extension-pages';
import { extensionPageQueryKey } from '@/lib/extensions';

/** The rules a drawn page broke, when the runtime refused it for them. */
function issuesOf(error: unknown): string[] {
  if (!(error instanceof ApiError)) return [];
  const issues = (error.body as { issues?: unknown } | undefined)?.issues;
  return Array.isArray(issues) ? issues.map(String) : [];
}

/** No enabled extension declares the page. */
function isMissing(error: unknown): boolean {
  return error instanceof ApiError && error.status === 404;
}

/** A failed read: `message`, then the catalog rules the drawn page broke. */
function ReadError({ message, error }: { message: string; error: unknown }) {
  const issues = issuesOf(error);
  return (
    <>
      <p role="alert" className="break-words text-destructive">
        {message}
      </p>
      {issues.length > 0 && (
        <ul className="list-disc space-y-1 pl-5 font-mono text-xs break-words text-muted-foreground">
          {issues.map((issue) => (
            <li key={issue}>{issue}</li>
          ))}
        </ul>
      )}
    </>
  );
}

/**
 * A page an extension draws with the generated-UI components. It reads the page when it
 * opens and again whenever the extension says the page has new data. A button press goes
 * to the extension, and the runtime's `page` event after it makes the page read itself again.
 */
export function ExtensionPageView({ extensionId, page }: { extensionId: string; page: string }) {
  const declared = useExtensionPages().find((entry) => entry.extensionId === extensionId && entry.name === page);
  const interval = declared?.refreshSeconds && declared.refreshSeconds * 1000;
  const { data, error, isLoading } = useQuery({
    queryKey: extensionPageQueryKey(extensionId, page),
    queryFn: () => runtimeApi.getExtensionPage(extensionId, page),
    retry: false,
    refetchInterval: ({ state }) => {
      if (!interval || state.fetchStatus !== 'idle' || isMissing(state.error)) return false;
      return state.error ? interval + 10_000 : interval;
    },
    // A page whose extension was disabled reads again when the tab is shown, so it
    // comes back once the extension is enabled in another tab.
    refetchOnWindowFocus: ({ state }) => isMissing(state.error),
  });
  const [sending, setSending] = useState<string | null>(null);
  const [pressError, setPressError] = useState<string | null>(null);
  const pressedNoteId = useId();

  const press = async (elementId: string) => {
    setSending(elementId);
    setPressError(null);
    try {
      await runtimeApi.pressExtensionPageButton(extensionId, page, elementId);
    } catch (failure) {
      setPressError(failure instanceof Error ? failure.message : 'Couldn’t send the press. Try again.');
    } finally {
      setSending(null);
    }
  };

  const header = (
    <PageHeader
      title={declared?.title ?? page}
      description={declared && `From the ${declared.extensionName} extension`}
    />
  );

  if (isLoading) {
    return (
      <Page>
        {header}
        <Skeleton className="h-64" />
      </Page>
    );
  }

  if (!data || (error && (!interval || isMissing(error)))) {
    return (
      <Page>
        {header}
        <Card className="px-4" data-testid="extension-page-error">
          <ReadError message={error?.message ?? 'The page could not be drawn.'} error={error} />
        </Card>
      </Page>
    );
  }

  const scope: UiScope = {
    ui: data.ui,
    attachments: null,
    viewer: undefined,
    sending,
    pressedNoteId,
    onPress: (id) => void press(id),
  };
  return (
    <Page>
      {header}
      <Card className="@container gap-3 px-4 sm:px-5" aria-busy={sending !== null} data-testid="extension-page">
        {error && <ReadError message={`Showing the last update. ${error.message}`} error={error} />}
        <UiElement id={data.ui.root} scope={scope} />
        {pressError && (
          <p role="alert" className="break-words text-destructive">
            {pressError}
          </p>
        )}
      </Card>
    </Page>
  );
}
