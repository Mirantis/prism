import { createFileRoute } from '@tanstack/react-router';
import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { Page } from '@/components/layout/page';
import { AgentHero } from '@/components/overview/agent-hero';
import { LlmProviderBanner } from '@/components/overview/llm-provider-banner';
import { OverviewStats } from '@/components/overview/overview-stats';
import { RecentConversations } from '@/components/overview/recent-conversations';
import { SetupChecklist } from '@/components/overview/setup-checklist';
import { runtimeApi } from '@/api/runtime-client';
import { useAgent, useSingleThreadMode } from '@/lib/agent-context';
import { useSetupSteps } from '@/hooks/use-setup-steps';
import { cn } from '@/lib/utils';

export const Route = createFileRoute('/')({
  component: OverviewPage,
});

function OverviewPage() {
  const agent = useAgent();
  const singleThread = useSingleThreadMode();
  const { data: details } = useQuery({
    queryKey: ['agent-details', agent.agentId],
    queryFn: () => runtimeApi.details(),
  });
  const setup = useSetupSteps();
  const complete = setup.steps.every((step) => step.done);
  // Decided once, on the first answers read after the page opened: a checklist that is complete
  // by then has nothing left to offer, and one completed while the page is open stays to show it.
  const [completeOnOpen, setCompleteOnOpen] = useState<boolean>();
  if (completeOnOpen === undefined && setup.current && !setup.failed) {
    setCompleteOnOpen(complete);
  }
  // Until then, answers kept from an earlier visit stand in, so the layout moves only when the
  // new ones differ.
  const showChecklist =
    completeOnOpen === undefined ? setup.failed || (setup.settled && !complete) : !completeOnOpen;
  const checklist = showChecklist ? <SetupChecklist setup={setup} /> : null;

  return (
    <Page className="space-y-6">
      <LlmProviderBanner />
      <AgentHero details={details} />
      <OverviewStats />
      {/* One conversation has no list to pick from: Chat in the sidebar opens it. */}
      {singleThread ? (
        checklist
      ) : (
        // One wrapper for both layouts: the list keeps its place when the checklist arrives.
        <div className={cn(checklist && 'grid gap-6 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)] [&>*]:min-w-0')}>
          <RecentConversations />
          {checklist}
        </div>
      )}
    </Page>
  );
}
