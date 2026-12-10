import { useQuery } from '@tanstack/react-query';
import type { LinkProps } from '@tanstack/react-router';
import { Clock, MessageSquare, MessagesSquare, Webhook } from 'lucide-react';
import { runtimeApi } from '@/api/runtime-client';
import { useAgent } from '@/lib/agent-context';
import type { Tone } from '@/lib/tones';
import { useRecentThreads } from '@/hooks/use-recent-threads';
import { useSlackStatus } from '@/hooks/use-slack-status';

export interface SetupStep {
  key: string;
  to: LinkProps['to'];
  icon: typeof Clock;
  tone: Tone;
  title: string;
  description: string;
  done: boolean;
}

export interface SetupSteps {
  steps: SetupStep[];
  /** Every answer is in, so the ticks and the Next marker land together. */
  settled: boolean;
  /**
   * Every answer is in and none is being read again. Answers kept from an earlier visit settle
   * at once, while the page reads them again as it opens.
   */
  current: boolean;
  /** An answer failed: that is not an unticked step. */
  failed: boolean;
  retry: () => void;
}

/** The first things to set up, each ticked off from the agent's own state. */
export function useSetupSteps(): SetupSteps {
  const agent = useAgent();
  const threads = useRecentThreads();
  const slack = useSlackStatus();
  const tasks = useQuery({
    queryKey: ['cron-tasks', agent.agentId],
    queryFn: () => runtimeApi.listCronTasks(),
  });
  const subscriptions = useQuery({
    queryKey: ['webhook-subscriptions', agent.agentId],
    queryFn: () => runtimeApi.listWebhookSubscriptions(),
  });
  const receiver = useQuery({
    queryKey: ['webhook-receiver', agent.agentId],
    queryFn: () => runtimeApi.getWebhookReceiver(),
  });

  const settled =
    !threads.isPending &&
    !slack.isLoading &&
    !tasks.isPending &&
    !subscriptions.isPending &&
    !receiver.isPending;
  const current =
    settled &&
    !threads.isFetching &&
    !slack.isFetching &&
    !tasks.isFetching &&
    !subscriptions.isFetching &&
    !receiver.isFetching;
  const failed =
    threads.isError || slack.isError || tasks.isError || subscriptions.isError || receiver.isError;
  const retry = () => {
    void threads.refetch();
    slack.refetch();
    void tasks.refetch();
    void subscriptions.refetch();
    void receiver.refetch();
  };

  const slackStep: SetupStep[] = slack.workspace
    ? [
        {
          key: 'slack',
          to: '/channels',
          icon: MessagesSquare,
          tone: 'teal',
          title: 'Link it to Slack',
          description: 'DM your agent or have it watch a channel.',
          done: slack.isLinked,
        },
      ]
    : [];

  const steps: SetupStep[] = [
    {
      key: 'conversation',
      to: '/chat',
      icon: MessageSquare,
      tone: 'primary',
      title: 'Have a first conversation',
      description: 'Tell your agent what to watch and how to act.',
      // A thread is titled from its first message, so a title means somebody said something.
      // The empty thread that opening Chat creates has none, and the daily thread's title is a
      // placeholder until a message names it, so neither counts.
      done: (threads.data ?? []).some(
        (thread) => Boolean(thread.title) && !thread.titleIsPlaceholder,
      ),
    },
    // Only with a Slack workspace connected: linking needs one, and that is set in the
    // runtime's environment rather than here.
    ...slackStep,
    {
      key: 'task',
      to: '/cron',
      icon: Clock,
      tone: 'warning',
      title: 'Schedule a recurring task',
      description: 'Run checks and reports on your schedule.',
      // A task that runs once, or one that is paused, is not a schedule.
      done: (tasks.data ?? []).some((task) => task.recurring && task.isActive),
    },
    {
      key: 'webhook',
      to: '/webhooks',
      icon: Webhook,
      tone: 'success',
      title: 'Trigger it from another system',
      description: 'Give an alerting or CI system its own endpoint.',
      // A subscription reaches the agent only while the receiver is on.
      done: receiver.data?.enabled === true && (subscriptions.data?.length ?? 0) > 0,
    },
  ];

  return { steps, settled, current, failed, retry };
}
