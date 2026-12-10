import { useId, useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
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

/**
 * A page an extension draws with the generated-UI components. It reads the page when it
 * opens and again whenever the extension says the page has new data. A button press goes
 * to the extension, and the page reads itself again when the press is handled.
 */
export function ExtensionPageView({ extensionId, page }: { extensionId: string; page: string }) {
  const queryClient = useQueryClient();
  const queryKey = extensionPageQueryKey(extensionId, page);
  const declared = useExtensionPages().find((entry) => entry.extensionId === extensionId && entry.name === page);
  const { data, error, isLoading } = useQuery({
    queryKey,
    queryFn: () => runtimeApi.getExtensionPage(extensionId, page),
    retry: false,
  });
  const [sending, setSending] = useState<string | null>(null);
  const [pressError, setPressError] = useState<string | null>(null);
  const pressedNoteId = useId();

  const press = async (elementId: string) => {
    setSending(elementId);
    setPressError(null);
    try {
      await runtimeApi.pressExtensionPageButton(extensionId, page, elementId);
      await queryClient.invalidateQueries({ queryKey });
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

  if (!data) {
    const issues = issuesOf(error);
    return (
      <Page>
        {header}
        <Card className="px-4" data-testid="extension-page-error">
          <p role="alert" className="break-words text-destructive">
            {error?.message ?? 'The page could not be drawn.'}
          </p>
          {issues.length > 0 && (
            <ul className="list-disc space-y-1 pl-5 font-mono text-xs break-words text-muted-foreground">
              {issues.map((issue) => (
                <li key={issue}>{issue}</li>
              ))}
            </ul>
          )}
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
