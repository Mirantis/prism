// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@testing-library/jest-dom/vitest';
import { ApiError } from '@/api/errors';
import type { ExtensionSummary } from '@/types';

const { api } = vi.hoisted(() => ({
  api: {
    enableExtension: vi.fn(),
    disableExtension: vi.fn(),
    uninstallExtension: vi.fn(),
  },
}));
vi.mock('@/api/runtime-client', () => ({ runtimeApi: api }));

import { ExtensionCard } from './extension-card';

const hello: ExtensionSummary = {
  id: 'hello-command',
  name: 'Hello command',
  version: '0.1.0',
  author: 'Example Author <author@example.com>',
  license: 'Apache-2.0',
  source: 'https://github.com/example/hello-command',
  description: 'Says hello.',
  interfaceVersion: '1.0.0',
  hosts: [],
  env: [
    { name: 'EXAMPLE_API_KEY', set: false },
    { name: 'EXAMPLE_REGION', set: true },
  ],
  access: 'access-1',
  enabled: true,
  development: false,
  status: 'loaded',
  error: null,
  commands: [{ name: 'hello', description: 'Greets someone', argumentHint: '<name>' }],
  llmProviders: [{ name: 'openai-compatible', models: ['gpt-x'], selected: true }],
  embeddingProviders: [],
  realtimeProviders: [{ name: 'example-voice', models: ['voice-1'], selected: false }],
  tools: [],
  triggers: [],
  pages: [],
  model: false,
  toolPolicy: false,
  resultFilter: false,
  worker: false,
  hooks: [],
  prompt: null,
  installedAt: '2026-12-01T10:00:00.000Z',
};

function renderCard(extension: ExtensionSummary) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  const invalidate = vi.spyOn(client, 'invalidateQueries');
  const view = render(
    <QueryClientProvider client={client}>
      <ExtensionCard extension={extension} />
    </QueryClientProvider>,
  );
  return { ...view, invalidate };
}

beforeEach(() => {
  vi.resetAllMocks();
});
afterEach(cleanup);

describe('ExtensionCard', () => {
  it('shows what the extension provides and whether each variable it reads is set', () => {
    renderCard(hello);
    expect(screen.getByTestId('extension-status')).toHaveTextContent('Loaded');
    expect(screen.getByText('/hello <name>')).toBeInTheDocument();
    expect(screen.getByText('openai-compatible')).toBeInTheDocument();
    expect(screen.getByText('Selected')).toBeInTheDocument();
    expect(screen.getByText('Realtime providers')).toBeInTheDocument();
    expect(screen.getByText('example-voice')).toBeInTheDocument();
    expect(screen.getByText('Environment variables')).toBeInTheDocument();
    expect(screen.getByText('EXAMPLE_API_KEY').parentElement).toHaveTextContent(/^EXAMPLE_API_KEYnot set$/);
    expect(screen.getByText('EXAMPLE_REGION').parentElement).toHaveTextContent(/^EXAMPLE_REGIONset$/);
    expect(screen.getByRole('link', { name: hello.source! })).toHaveAttribute('href', hello.source);
  });

  it('shows the tools, triggers and access an extension declares', () => {
    renderCard({
      ...hello,
      interfaceVersion: '1.1.0',
      tools: [{ name: 'lookup', description: 'Looks up a record' }],
      triggers: [
        { name: 'poll', description: 'Checks the feed', intervalSeconds: 300, webhookPath: null },
        {
          name: 'push',
          description: 'Receives a push',
          intervalSeconds: null,
          webhookPath: '/agents/extensions/hello-command/triggers/push',
        },
      ],
      model: true,
      toolPolicy: true,
      resultFilter: true,
      worker: true,
      hooks: ['prompt-submit', 'turn-end'],
      prompt: 'Prefer the lookup tool for records.',
    });
    expect(screen.getByText('lookup').parentElement).toHaveTextContent('lookup Looks up a record');
    expect(screen.getByText('poll').closest('li')).toHaveTextContent('Every 5m');
    expect(screen.getByText('poll').closest('li')).toHaveTextContent('Checks the feed');
    expect(screen.getByText('push').closest('li')).toHaveTextContent(
      'Webhook /agents/extensions/hello-command/triggers/push',
    );
    expect(screen.getByText("Uses the agent's model")).toBeInTheDocument();
    expect(screen.getByText('Sees every tool call and can refuse it')).toBeInTheDocument();
    expect(screen.getByText('Runs in the background while enabled')).toBeInTheDocument();
    expect(screen.getByText('Sees every tool result and can change it')).toBeInTheDocument();
    expect(screen.getByText('Sees every message before it is stored and can refuse it')).toBeInTheDocument();
    expect(screen.getByText('Can ask the agent to go on when a turn ends')).toBeInTheDocument();
    expect(screen.getByTestId('extension-prompt')).toHaveTextContent('Prefer the lookup tool for records.');
    expect(screen.queryByRole('button', { name: 'Show all' })).toBeNull();
  });

  it('shows only the access an extension declares', () => {
    renderCard(hello);
    for (const label of ['Tools', 'Triggers', 'Model', 'Tool calls', 'Tool results', 'System prompt']) {
      expect(screen.queryByText(label)).toBeNull();
    }
  });

  it('cuts a long prompt section until it is opened', () => {
    const prompt = Array.from({ length: 6 }, (_, i) => `Rule ${i + 1}.`).join('\n');
    renderCard({ ...hello, prompt });
    const text = screen.getByTestId('extension-prompt');
    expect(text).toHaveClass('line-clamp-3');
    fireEvent.click(screen.getByRole('button', { name: 'Show all' }));
    expect(text).not.toHaveClass('line-clamp-3');
    expect(screen.getByRole('button', { name: 'Show less' })).toHaveAttribute('aria-expanded', 'true');
  });

  it('shows why a failed extension did not load', () => {
    renderCard({ ...hello, status: 'failed', error: 'not a component' });
    expect(screen.getByTestId('extension-status')).toHaveTextContent('Failed');
    expect(screen.getByRole('alert')).toHaveTextContent('not a component');
  });

  it('shows the refusal when the extension cannot be disabled', async () => {
    api.disableExtension.mockRejectedValue(
      new ApiError('openai-compatible is the selected LLM_PROVIDER', {}, 409),
    );
    renderCard(hello);
    fireEvent.click(screen.getByRole('switch', { name: 'Enable Hello command' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('selected LLM_PROVIDER');
    expect(api.disableExtension).toHaveBeenCalledWith('hello-command');
  });

  it('enables with the access the card shows', async () => {
    api.enableExtension.mockResolvedValue({ ...hello, enabled: true });
    renderCard({ ...hello, enabled: false, status: 'disabled' });
    fireEvent.click(screen.getByRole('switch', { name: 'Enable Hello command' }));
    await waitFor(() => expect(api.enableExtension).toHaveBeenCalledWith('hello-command', 'access-1'));
  });

  it('reloads the list and shows the refusal when the access changed since it loaded', async () => {
    api.enableExtension.mockRejectedValue(
      new ApiError('hello-command declares other hosts or environment variables now', {}, 409),
    );
    const { invalidate } = renderCard({ ...hello, enabled: false, status: 'disabled' });
    fireEvent.click(screen.getByRole('switch', { name: 'Enable Hello command' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('declares other hosts');
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['extensions'] });
  });

  it('uninstalls only after the confirmation, and shows a refusal in it', async () => {
    api.uninstallExtension.mockRejectedValue(new ApiError('openai-compatible is the selected LLM_PROVIDER', {}, 409));
    renderCard(hello);
    fireEvent.click(screen.getByRole('button', { name: 'Uninstall Hello command' }));
    expect(api.uninstallExtension).not.toHaveBeenCalled();

    const dialog = await screen.findByRole('alertdialog');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Uninstall' }));
    expect(await within(dialog).findByRole('alert')).toHaveTextContent('selected LLM_PROVIDER');
    expect(api.uninstallExtension).toHaveBeenCalledWith('hello-command');
  });

  it('offers no uninstall for a development extension', () => {
    renderCard({ ...hello, development: true, installedAt: null });
    expect(screen.queryByRole('button', { name: 'Uninstall Hello command' })).toBeNull();
    expect(screen.getByText(/Delete its file/)).toBeInTheDocument();
  });
});
