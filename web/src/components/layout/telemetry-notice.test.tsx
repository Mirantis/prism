// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { TelemetryNotice } from './telemetry-notice';

const { mockApi } = vi.hoisted(() => ({
  mockApi: { telemetryNotice: vi.fn(), markTelemetryNoticeSeen: vi.fn() },
}));

vi.mock('@/api/runtime-client', () => ({ runtimeApi: mockApi }));

function renderNotice() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <TelemetryNotice />
    </QueryClientProvider>,
  );
}

describe('TelemetryNotice', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockApi.markTelemetryNoticeSeen.mockResolvedValue(undefined);
  });

  afterEach(() => {
    cleanup();
  });

  it('links to the docs and hides once the person dismisses it', async () => {
    mockApi.telemetryNotice.mockResolvedValue({ show: true });
    renderNotice();

    await screen.findByRole('region', { name: 'Usage data' });
    expect(screen.getByRole('link', { name: 'What is sent' }).getAttribute('href')).toContain(
      'docs/configuration.md#observability',
    );

    fireEvent.click(screen.getByRole('button', { name: 'Got it' }));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Usage data' })).toBeNull());
    expect(mockApi.markTelemetryNoticeSeen).toHaveBeenCalledOnce();
  });

  it('shows nothing when the runtime has no notice to show', async () => {
    mockApi.telemetryNotice.mockResolvedValue({ show: false });
    renderNotice();

    await waitFor(() => expect(mockApi.telemetryNotice).toHaveBeenCalled());
    expect(screen.queryByRole('region', { name: 'Usage data' })).toBeNull();
  });
});
