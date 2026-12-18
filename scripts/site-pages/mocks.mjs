// Invented responses for the pages a demo runtime cannot fill: a Slack workspace, computers and extensions.
const ago = (h) => new Date(Date.now() - h * 3600e3).toISOString();
const ext = (o) => ({
  author: 'Example Co', license: 'Apache-2.0', source: null, interfaceVersion: '1.0.0', hosts: [], env: [], access: 'a1', enabled: true,
  development: false, status: 'loaded', error: null, commands: [], llmProviders: [], embeddingProviders: [], realtimeProviders: [],
  tools: [], triggers: [], pages: [], model: false, toolPolicy: false, worker: false, resultFilter: false, prompt: null, installedAt: ago(200), ...o,
});
const computer = (o) => ({
  kind: 'remote', connection: 'connected', platform: 'darwin', clientVersion: '1.4.0', display: { width: 1512, height: 982 },
  capabilities: ['screen', 'input'], problems: [], lastConnectedAt: ago(2), lastSeenAt: ago(0), owner: null, controller: null, ...o,
});
export const MOCKS = {
  '/agents/slack/workspaces': { workspaces: [{ teamId: 'T0EXAMPLE', teamName: 'Example Co', botUserId: 'U0ATLAS' }] },
  '/agents/slack-link-status': { hasDmMapping: true, hasChannelMapping: true, slackUserId: 'U0DEMO' },
  '/agents/slack-channel-mappings': { channels: [
    { id: 'm1', channelId: 'C0ALERTS', channelName: 'platform-alerts', agentName: 'Atlas', linkedAt: ago(400), isMain: true },
    { id: 'm2', channelId: 'C0PAY', channelName: 'payments-team', agentName: 'Atlas', linkedAt: ago(300), isMain: false },
    { id: 'm3', channelId: 'C0ONCALL', channelName: 'on-call', agentName: 'Atlas', linkedAt: ago(100), isMain: false },
  ] },
  '/agents/slack-heartbeat-trigger': [{ id: 't1', agentId: 'a', userId: 'u', connectionId: 'T0EXAMPLE', slackChannelId: 'C0ALERTS', slackChannelName: 'platform-alerts', isActive: true, throttleSeconds: 300, includeAppMessages: true, lastTriggeredAt: ago(5), createdAt: ago(400), updatedAt: ago(5) }],
  '/agents/computers': { computers: [
    computer({ id: 'local', kind: 'local', name: 'Prism desktop', platform: 'linux', clientVersion: null, display: { width: 1280, height: 800 } }),
    computer({ id: 'c-mbp', name: 'Design MacBook' }),
    computer({ id: 'c-win', name: 'QA laptop', platform: 'win32', connection: 'disconnected', lastSeenAt: ago(30) }),
  ] },
  '/agents/extensions': [
    ext({ id: 'release-notes', name: 'Release notes', version: '1.2.0', description: 'Writes release notes from the merged pull requests since the last tag.', hosts: ['api.github.com'], env: [{ name: 'GITHUB_TOKEN', set: true }], commands: [{ name: 'release-notes', description: 'Draft notes for the next release', argumentHint: '<tag>' }], tools: [{ name: 'list_merged_prs', description: 'Pull requests merged since a tag' }], model: true }),
    ext({ id: 'secret-guard', name: 'Secret guard', version: '0.9.1', description: 'Masks API keys and tokens in tool results before the model reads them.', resultFilter: true, toolPolicy: true }),
    ext({ id: 'status-page', name: 'Status page', version: '2.0.0', description: 'Wakes the agent when a monitored status page reports an incident.', hosts: ['status.example.com'], triggers: [{ name: 'incident', description: 'A new incident on the status page', intervalSeconds: 300, webhookPath: null }] }),
  ],
};
const STATUS = { available: true, running: true, starting: false, paused: false, secure: false, controller: null, owner: null, waiting: [], help: [] };
for (const c of MOCKS['/agents/computers'].computers) MOCKS[`/agents/computers/${c.id}`] = { ...STATUS, ...c, computerId: c.id };

export async function mock(page) {
  await page.route('**/agents/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    if (route.request().method() === 'GET' && path in MOCKS) return route.fulfill({ json: MOCKS[path] });
    return route.fallback();
  });
  // The chat socket's `computer` frame lists the computers again.
  const list = MOCKS['/agents/computers'].computers;
  await page.routeWebSocket(/\/api\/ws/, (ws) => {
    const server = ws.connectToServer();
    server.onMessage((m) => ws.send(typeof m === 'string' ? withComputers(m, list) : m));
    ws.onMessage((m) => server.send(m));
  });
}

// A socket frame with every `computers` list in it replaced by `list`. Each computer holds arrays of
// its own, so the frame is parsed rather than matched as text.
export function withComputers(frame, list) {
  if (!frame.includes('"computers"')) return frame;
  let data;
  try {
    data = JSON.parse(frame);
  } catch {
    return frame;
  }
  const swap = (v) => {
    if (Array.isArray(v)) return v.map(swap);
    if (!v || typeof v !== 'object') return v;
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, k === 'computers' && Array.isArray(x) ? list : swap(x)]));
  };
  return JSON.stringify(swap(data));
}
