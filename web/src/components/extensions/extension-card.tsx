import { useState, type ReactNode } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Puzzle, Trash2 } from 'lucide-react';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Switch } from '@/components/ui/switch';
import { IconTile } from '@/components/shared/icon-tile';
import { ApiError } from '@/api/errors';
import { runtimeApi } from '@/api/runtime-client';
import { EXTENSIONS_QUERY_KEY, EXTENSION_COMMANDS_QUERY_KEY, refreshExtensions } from '@/lib/extensions';
import { TONE_DOT, type Tone } from '@/lib/tones';
import { cn } from '@/lib/utils';
import type { ExtensionProvider, ExtensionSummary } from '@/types';

const STATUS: Record<ExtensionSummary['status'], { label: string; tone: Tone }> = {
  loaded: { label: 'Loaded', tone: 'success' },
  disabled: { label: 'Disabled', tone: 'neutral' },
  failed: { label: 'Failed', tone: 'danger' },
};

/** One labelled line of what the extension provides or needs. */
function Detail({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1 sm:flex-row sm:gap-3">
      <dt className="w-44 shrink-0 text-xs font-medium text-muted-foreground">{label}</dt>
      <dd className="flex min-w-0 flex-wrap items-center gap-1.5 text-sm">{children}</dd>
    </div>
  );
}

function ProviderList({ providers }: { providers: ExtensionProvider[] }) {
  return providers.map((p) => (
    <span key={p.name} className="inline-flex items-center gap-1.5">
      <code className="font-mono text-xs">{p.name}</code>
      {p.models.length > 0 && <span className="text-xs text-muted-foreground">({p.models.join(', ')})</span>}
      {p.selected && <Badge variant="secondary">Selected</Badge>}
    </span>
  ));
}

/** An installed extension on the Extensions page: what it is, what it adds, and the controls to turn it off or remove it. */
export function ExtensionCard({ extension }: { extension: ExtensionSummary }) {
  const queryClient = useQueryClient();
  const [confirming, setConfirming] = useState(false);
  const status = STATUS[extension.status];

  const toggle = useMutation({
    mutationFn: (enabled: boolean) =>
      enabled
        ? runtimeApi.enableExtension(extension.id, extension.access)
        : runtimeApi.disableExtension(extension.id),
    onSuccess: (updated) => {
      queryClient.setQueryData<ExtensionSummary[]>(EXTENSIONS_QUERY_KEY, (rows) =>
        rows?.map((row) => (row.id === updated.id ? updated : row)),
      );
      return queryClient.invalidateQueries({ queryKey: EXTENSION_COMMANDS_QUERY_KEY });
    },
    // A 409 on enable means the hosts or env changed since the list loaded, so the card shows the new ones.
    onError: (err, enabled) => {
      if (!enabled || !(err instanceof ApiError) || err.status !== 409) return;
      return queryClient.invalidateQueries({ queryKey: EXTENSIONS_QUERY_KEY });
    },
  });

  const uninstall = useMutation({
    mutationFn: () => runtimeApi.uninstallExtension(extension.id),
    onSuccess: () => {
      setConfirming(false);
      return refreshExtensions(queryClient);
    },
  });

  return (
    <Card className="gap-4 p-4" aria-label={`Extension ${extension.name}`}>
      <div className="flex items-start justify-between gap-3">
        <div className="flex min-w-0 items-start gap-3">
          <IconTile icon={Puzzle} tone={status.tone} size="md" />
          <div className="min-w-0 space-y-1">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              <h3 className="font-medium break-words text-strong">{extension.name}</h3>
              <span className="text-xs text-muted-foreground">v{extension.version}</span>
              <span data-testid="extension-status" className="inline-flex items-center gap-1.5 text-xs font-medium">
                <span className={cn('inline-flex size-2 rounded-full', TONE_DOT[status.tone])} />
                {status.label}
              </span>
              {extension.development && <Badge variant="outline">Development</Badge>}
            </div>
            <p className="text-xs break-words text-muted-foreground">
              <code className="font-mono">{extension.id}</code> · {extension.author} · {extension.license}
            </p>
            {extension.description && <p className="text-sm break-words text-foreground/75">{extension.description}</p>}
            {extension.source && (
              <a
                href={extension.source}
                target="_blank"
                rel="noopener noreferrer"
                className="block text-xs break-all text-primary underline-offset-4 hover:underline"
              >
                {extension.source}
              </a>
            )}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <span className="text-xs text-muted-foreground">
            {toggle.isPending ? 'Updating…' : extension.enabled ? 'Enabled' : 'Disabled'}
          </span>
          <Switch
            checked={extension.enabled}
            onCheckedChange={(checked: boolean) => toggle.mutate(checked)}
            disabled={toggle.isPending}
            aria-label={`Enable ${extension.name}`}
          />
        </div>
      </div>

      {extension.error && (
        <p role="alert" className={cn('text-sm break-words', extension.status === 'failed' ? 'text-destructive' : 'text-warning')}>
          {extension.error}
        </p>
      )}
      {toggle.error && (
        <p role="alert" className="text-sm break-words text-destructive">
          {toggle.error.message}
        </p>
      )}

      <dl className="space-y-2">
        {extension.commands.length > 0 && (
          <Detail label="Commands">
            {extension.commands.map((c) => (
              <code key={c.name} className="font-mono text-xs" title={c.description}>
                /{c.name}
                {c.argumentHint && ` ${c.argumentHint}`}
              </code>
            ))}
          </Detail>
        )}
        {extension.llmProviders.length > 0 && (
          <Detail label="LLM providers">
            <ProviderList providers={extension.llmProviders} />
          </Detail>
        )}
        {extension.embeddingProviders.length > 0 && (
          <Detail label="Embedding providers">
            <ProviderList providers={extension.embeddingProviders} />
          </Detail>
        )}
        {extension.realtimeProviders.length > 0 && (
          <Detail label="Realtime providers">
            <ProviderList providers={extension.realtimeProviders} />
          </Detail>
        )}
        {extension.hosts.length > 0 && (
          <Detail label="Network access">
            {extension.hosts.map((host) => (
              <code key={host} className="font-mono text-xs">
                {host}
              </code>
            ))}
          </Detail>
        )}
        {extension.env.length > 0 && (
          <Detail label="Environment variables">
            {extension.env.map((variable) => (
              <span key={variable.name} className="inline-flex items-center gap-1.5">
                <code className="font-mono text-xs">{variable.name}</code>
                <span className={cn('text-xs', variable.set ? 'text-muted-foreground' : 'text-warning')}>
                  {variable.set ? 'set' : 'not set'}
                </span>
              </span>
            ))}
          </Detail>
        )}
      </dl>

      <div className="flex items-center justify-end">
        {extension.development ? (
          <p className="text-xs text-muted-foreground">
            A development extension. Delete its file from the development directory to remove it.
          </p>
        ) : (
          <Button
            variant="outline"
            size="sm"
            onClick={() => setConfirming(true)}
            aria-label={`Uninstall ${extension.name}`}
          >
            <Trash2 />
            Uninstall
          </Button>
        )}
      </div>

      <AlertDialog
        open={confirming}
        onOpenChange={(open) => {
          setConfirming(open);
          if (!open) uninstall.reset();
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Uninstall {extension.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              The agent loses the commands and providers it adds.
            </AlertDialogDescription>
          </AlertDialogHeader>
          {uninstall.error && (
            <p role="alert" className="text-sm break-words text-destructive">
              {uninstall.error.message}
            </p>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={uninstall.isPending}
              onClick={() => uninstall.mutate()}
              className="bg-destructive text-white hover:bg-destructive/90"
            >
              {uninstall.isPending ? 'Uninstalling…' : 'Uninstall'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Card>
  );
}
