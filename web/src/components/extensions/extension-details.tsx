import type { ReactNode } from 'react';
import { Link } from '@tanstack/react-router';
import { Badge } from '@/components/ui/badge';
import { formatInterval } from '@/lib/format';
import { cn } from '@/lib/utils';
import type { ExtensionProvider, ExtensionSummary } from '@/types';
import { ExtensionPrompt } from './extension-prompt';

/** What each hook lets the extension do. */
const HOOK_LABELS: Record<string, string> = {
  'conversation-start': 'Adds context when a conversation starts',
  'prompt-submit': 'Sees every message before it is stored and can refuse it',
  'before-tool': 'Sees every tool call and can refuse it',
  'after-tool': 'Sees every tool result and can change it',
  'turn-end': 'Can ask the agent to go on when a turn ends',
};

/** One labelled line of what the extension provides or needs. */
function Detail({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1 sm:flex-row sm:gap-3">
      <dt className="w-44 shrink-0 text-xs font-medium text-muted-foreground">{label}</dt>
      <dd className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5 text-sm">{children}</dd>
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

/** A name with its description, one per line. */
function NamedList({ items }: { items: { key: string; name: ReactNode; description: string }[] }) {
  return (
    <ul className="w-full space-y-1">
      {items.map((item) => (
        <li key={item.key} className="break-words">
          {item.name}
          <span className="text-xs text-muted-foreground"> {item.description}</span>
        </li>
      ))}
    </ul>
  );
}

function triggerSchedule(trigger: ExtensionSummary['triggers'][number]): ReactNode {
  if (trigger.webhookPath) {
    return (
      <>
        <Badge variant="outline">Webhook</Badge> <code className="font-mono text-xs break-all">{trigger.webhookPath}</code>
      </>
    );
  }
  if (trigger.intervalSeconds != null) {
    return <Badge variant="outline">Every {formatInterval(trigger.intervalSeconds * 1000)}</Badge>;
  }
  return null;
}

/** What an installed extension adds to the agent and what it may access, one line per kind it declares. */
export function ExtensionDetails({ extension }: { extension: ExtensionSummary }) {
  return (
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
      {extension.tools.length > 0 && (
        <Detail label="Tools">
          <NamedList
            items={extension.tools.map((tool) => ({
              key: tool.name,
              name: <code className="font-mono text-xs">{tool.name}</code>,
              description: tool.description,
            }))}
          />
        </Detail>
      )}
      {extension.triggers.length > 0 && (
        <Detail label="Triggers">
          <NamedList
            items={extension.triggers.map((trigger) => ({
              key: trigger.name,
              name: (
                <span className="inline-flex flex-wrap items-center gap-1.5">
                  <code className="font-mono text-xs">{trigger.name}</code>
                  {triggerSchedule(trigger)}
                </span>
              ),
              description: trigger.description,
            }))}
          />
        </Detail>
      )}
      {extension.pages.length > 0 && (
        <Detail label="Pages">
          {extension.pages.map((page) =>
            extension.status === 'loaded' ? (
              <Link
                key={page.name}
                to="/pages/$extensionId/$page"
                params={{ extensionId: extension.id, page: page.name }}
                className="text-primary underline decoration-primary/40 underline-offset-2 hover:decoration-primary"
              >
                {page.title}
              </Link>
            ) : (
              <span key={page.name}>{page.title}</span>
            ),
          )}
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
      {extension.model && <Detail label="Model">Uses the agent's model</Detail>}
      {extension.toolPolicy && <Detail label="Tool calls">Sees every tool call and can refuse it</Detail>}
      {extension.worker && <Detail label="Worker">Runs in the background while enabled</Detail>}
      {extension.resultFilter && <Detail label="Tool results">Sees every tool result and can change it</Detail>}
      {extension.hooks.length > 0 && (
        <Detail label="Hooks">
          {extension.hooks.map((hook) => (
            <span key={hook} className="w-full">
              {HOOK_LABELS[hook] ?? hook}
            </span>
          ))}
        </Detail>
      )}
      {extension.prompt && (
        <Detail label="System prompt">
          <ExtensionPrompt text={extension.prompt} />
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
  );
}
