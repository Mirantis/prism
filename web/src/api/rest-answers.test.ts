import { readFileSync } from 'node:fs';
import { afterEach, expect, it, vi } from 'vitest';
import { runtimeApi } from './runtime-client';

/** The answers that the backend's tests recorded. The terminal and Mac clients' tests read them too. */
const answers = JSON.parse(
  readFileSync(new URL('../../../backend/src/protocol/fixtures/rest-answers.json', import.meta.url), 'utf8'),
) as Record<string, unknown>;

afterEach(() => vi.unstubAllGlobals());

/** Runs a request against a recorded answer, and checks that the answer has each field the web UI reads. */
function reads<T>(answer: string, run: () => Promise<T>, one: (value: T) => unknown, fields: string[]): void {
  it(`reads ${answer}`, async () => {
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify(answers[answer]), { status: 200 }));
    const value = one(await run()) as Record<string, unknown>;
    for (const field of fields) expect(value, field).toHaveProperty(field);
  });
}

/** `fields<Type>()(…)` accepts only the names that the type has. */
const fields =
  <T>() =>
  (...names: Array<keyof T & string>): string[] =>
    names;
type Of<T extends (...args: never[]) => Promise<unknown>> = Awaited<ReturnType<T>>;
type Item<T> = T extends Array<infer I> ? I : never;

const same = <T>(value: T): T => value;
const first = <T>(list: T[]): T => list[0]!;
const range = { from: '2000-01-01T00:00:00.000Z', to: '2100-01-01T00:00:00.000Z' };

reads('me', runtimeApi.me, same, fields<Of<typeof runtimeApi.me>>()('agentId', 'userId', 'name', 'hasComputer', 'threadMode'));
reads('details', runtimeApi.details, same,
  fields<Of<typeof runtimeApi.details>>()('id', 'name', 'soulMd', 'agentMd', 'model', 'verbose', 'lockedIn', 'timezone', 'status', 'lastHeartbeat'));
reads('threads', () => runtimeApi.listThreads('a', 'u'), first,
  fields<Item<Of<typeof runtimeApi.listThreads>>>()('id', 'title', 'titleIsPlaceholder', 'workspaceRoot', 'createdAt', 'updatedAt'));
reads('latestThread', () => runtimeApi.getOrCreateLatestThread('a', 'u'), same, fields<Of<typeof runtimeApi.getOrCreateLatestThread>>()('id', 'title', 'createdAt'));
reads('createThread', () => runtimeApi.createThread('a', 'u'), same, fields<Of<typeof runtimeApi.createThread>>()('id', 'title', 'createdAt'));
reads('thread', () => runtimeApi.getThread('a', 'u', 't'), (value) => value.messages![1],
  fields<Item<NonNullable<Of<typeof runtimeApi.getThread>['messages']>>>()('id', 'threadId', 'role', 'content', 'triggeredBy', 'toolCalls', 'blocks', 'isCompacted', 'createdAt'));
reads('threadContext', () => runtimeApi.getContextBreakdown('t'), same,
  fields<Of<typeof runtimeApi.getContextBreakdown>>()('modelId', 'windowTokens', 'usedTokens', 'measured', 'categories', 'freeTokens', 'mcpTools', 'deferredTools', 'skills'));
reads('goals', runtimeApi.listGoals, first, fields<Item<Of<typeof runtimeApi.listGoals>>>()('id', 'threadId', 'objective', 'status', 'tokensUsed', 'turnCount', 'maxTurns', 'lastReason'));
reads('provider', runtimeApi.getLlmProvider, same, fields<Of<typeof runtimeApi.getLlmProvider>>()('provider', 'missingSettings'));
reads('model', runtimeApi.getModel, same, fields<Of<typeof runtimeApi.getModel>>()('model'));
reads('heartbeatModel', runtimeApi.getHeartbeatModel, same, fields<Of<typeof runtimeApi.getHeartbeatModel>>()('model', 'effective'));
reads('cronModel', runtimeApi.getCronModel, same, fields<Of<typeof runtimeApi.getCronModel>>()('model', 'effective'));
reads('modelSelection', runtimeApi.getModelSelection, same, fields<Of<typeof runtimeApi.getModelSelection>>()('mode', 'tiers'));
reads('documentHistory', () => runtimeApi.documentRevisions('soulMd'), same, fields<Of<typeof runtimeApi.documentRevisions>>()('field', 'bound', 'drifted', 'revisions'));
reads('documentRevision', () => runtimeApi.documentRevision('soulMd', 'r'), same, fields<Of<typeof runtimeApi.documentRevision>>()('id', 'content', 'actor', 'method', 'createdAt'));
reads('heartbeatStatus', runtimeApi.heartbeatStatus, same, fields<Of<typeof runtimeApi.heartbeatStatus>>()('isActive', 'lastRun', 'isRunning', 'consecutiveErrors'));
reads('heartbeatDelivery', runtimeApi.heartbeatDelivery, same, fields<Of<typeof runtimeApi.heartbeatDelivery>>()('deliverTo', 'channelIds'));
reads('telemetryNotice', runtimeApi.telemetryNotice, same, fields<Of<typeof runtimeApi.telemetryNotice>>()('show'));
reads('feedback', runtimeApi.getFeedbackAvailability, same, fields<Of<typeof runtimeApi.getFeedbackAvailability>>()('available'));
reads('updateStatus', runtimeApi.updateStatus, same,
  fields<Of<typeof runtimeApi.updateStatus>>()('enabled', 'reason', 'currentVersion', 'latestVersion', 'updateAvailable', 'checkedAt', 'applying', 'lastAttempt'));
reads('codingAgents', runtimeApi.codingAgents, first,
  fields<Item<Of<typeof runtimeApi.codingAgents>>>()('agent', 'name', 'available', 'subscription', 'forced', 'account', 'attempt'));
reads('chatGptStatus', runtimeApi.chatGptAuthStatus, same, fields<Of<typeof runtimeApi.chatGptAuthStatus>>()('enabled', 'signedIn', 'email', 'expiresAt', 'signInPending'));
reads('tasks', runtimeApi.listCronTasks, first,
  fields<Item<Of<typeof runtimeApi.listCronTasks>>>()('id', 'name', 'schedule', 'recurring', 'instruction', 'isActive', 'nextRunAt', 'deliverTo', 'channelIds', 'trigger', 'check', 'workflow', 'hasWorkflow'));
reads('webhookReceiver', runtimeApi.getWebhookReceiver, same, fields<Of<typeof runtimeApi.getWebhookReceiver>>()('enabled', 'port', 'publicUrl'));
reads('webhooks', runtimeApi.listWebhookSubscriptions, first,
  fields<Item<Of<typeof runtimeApi.listWebhookSubscriptions>>>()('id', 'name', 'description', 'events', 'prompt', 'deliverTo', 'slackChannelIds', 'deliverOnly', 'isActive', 'authType', 'hasSecret'));
reads('slackLink', runtimeApi.slackLinkStatus, same, fields<Of<typeof runtimeApi.slackLinkStatus>>()('hasDmMapping', 'hasChannelMapping'));
reads('teamsLink', runtimeApi.teamsLinkStatus, same, fields<Of<typeof runtimeApi.teamsLinkStatus>>()('hasDmMapping', 'hasChannelMapping'));
reads('skills', () => runtimeApi.listSkills(), first, fields<Item<Of<typeof runtimeApi.listSkills>>>()('name', 'description', 'dirName', 'source'));
reads('plugins', runtimeApi.listPlugins, first, fields<Item<Of<typeof runtimeApi.listPlugins>>>()('id', 'name', 'skills', 'mcpServers', 'hooks', 'diagnostics'));
reads('usage', () => runtimeApi.llmUsage(24), same, fields<Of<typeof runtimeApi.llmUsage>>()('windowHours', 'totalTokens', 'cacheHitPercent', 'calls', 'byModel'));
reads('toolCalls', () => runtimeApi.listToolCalls(), (value) => value.items[0],
  fields<Item<Of<typeof runtimeApi.listToolCalls>['items']>>()('id', 'tool', 'input', 'output', 'success', 'threadId', 'threadTitle', 'triggeredBy'));
reads('webhookRuns', () => runtimeApi.listWebhookRuns(), (value) => value.items[0],
  fields<Item<Of<typeof runtimeApi.listWebhookRuns>['items']>>()('id', 'name', 'event', 'status', 'error', 'createdAt', 'finishedAt', 'message'));
reads('webhookRun', () => runtimeApi.getWebhookRun('r'), same, fields<Of<typeof runtimeApi.getWebhookRun>>()('id', 'status', 'delivered'));
reads('spending', () => runtimeApi.spendingSummary(range), same, fields<Of<typeof runtimeApi.spendingSummary>>()('costUsd', 'calls', 'unpricedCalls', 'byKind', 'byCategory', 'byModel', 'byPurpose'));
reads('spendingPeriods', () => runtimeApi.spendingPeriods('day', 3), same, fields<Of<typeof runtimeApi.spendingPeriods>>()('period', 'timezone', 'periods'));
reads('spendingThreads', () => runtimeApi.spendingThreads(range, { limit: 25, offset: 0 }), same, fields<Of<typeof runtimeApi.spendingThreads>>()('threads', 'nextOffset'));
reads('spendingThread', () => runtimeApi.spendingThread('t'), same, fields<Of<typeof runtimeApi.spendingThread>>()('threadId', 'title', 'opensInChat', 'requests', 'unattributed'));
