import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ArrowUpRight, ChartNoAxesColumn } from 'lucide-react';
import { runtimeApi } from '@/api/runtime-client';
import { Button } from '@/components/ui/button';

const DETAILS_URL = 'https://github.com/Mirantis/prism/blob/main/docs/configuration.md#observability';

/** Shown once per install while the runtime's product telemetry goes to the Prism team. */
export function TelemetryNotice() {
  const queryClient = useQueryClient();
  const { data } = useQuery({
    queryKey: ['telemetry-notice'],
    queryFn: runtimeApi.telemetryNotice,
  });
  const dismiss = useMutation({
    mutationFn: runtimeApi.markTelemetryNoticeSeen,
    onSuccess: () => queryClient.setQueryData(['telemetry-notice'], { show: false }),
  });
  if (!data?.show) return null;

  return (
    <section
      aria-label="Usage data"
      data-testid="telemetry-notice"
      className="mx-4 mb-2 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl bg-card px-3 py-2 text-sm ring-1 ring-foreground/10 md:mx-6"
    >
      <ChartNoAxesColumn aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
      <p className="min-w-0 flex-1 basis-48">Prism sends usage data to Mirantis.</p>
      <a
        href={DETAILS_URL}
        target="_blank"
        rel="noreferrer"
        className="inline-flex items-center gap-1 rounded-sm text-xs font-medium text-primary-soft hover:underline focus-visible:outline-2 focus-visible:outline-ring"
      >
        What is sent <ArrowUpRight aria-hidden="true" className="size-3.5" />
      </a>
      <Button size="sm" variant="outline" disabled={dismiss.isPending} onClick={() => dismiss.mutate()}>
        Got it
      </Button>
    </section>
  );
}
