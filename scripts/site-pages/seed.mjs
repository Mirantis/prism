// Writes the invented demo data the site's web UI pages show into a capture runtime's database.
import { randomUUID } from 'node:crypto';
import { DatabaseSync } from 'node:sqlite';

const HOUR = 3600e3;
const DAY = 24 * HOUR;

// A seeded generator, so each capture draws the same charts.
function random(seed) {
  let a = seed;
  const next = () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const int = (lo, hi) => lo + Math.floor(next() * (hi - lo + 1));
  return { next, int, pick: (list) => list[int(0, list.length - 1)] };
}

const THREADS = [
  ['EU rollout', 0.2, 'Roll out the retry fix to the EU region and tell me when it is done.',
    'The retry fix runs in **eu-west-1**. All six pods are ready, and the checkout error rate is 0.3%, down from 2.1%.'],
  ['Kubernetes cost review', 3, 'Which namespaces cost the most this month?',
    '`analytics` leads at $1,840, then `payments` at $1,210. Most of the analytics cost is two idle GPU nodes.'],
  ['Set up nightly backups', 26, 'Back up the orders database every night at 02:00.',
    'Done. The scheduled task **Nightly backup check** runs at 02:30 and tells you only if a backup fails.'],
  ['Weekly on-call summary', 50, 'Every Friday, summarise the on-call week for me.', 'I will post the summary every Friday at 16:00.'],
  ['Migrate auth to Postgres 16', 75, 'Plan the auth database move to Postgres 16.', 'Here is a four-step plan with a 10-minute write freeze.'],
];

const TASKS = [
  ['Weekday stale PR summary', '0 9 * * 1-5', 'List pull requests in payments-api with no review for two days and post a summary.', 1],
  ['Nightly backup check', '30 2 * * *', "Check that last night's Postgres backups finished and can be restored. Post only when one failed.", 1],
  ['Certificate expiry watch', '0 8 * * 1', 'Find TLS certificates on example.com hosts that expire in the next 21 days.', 1],
  ['Weekly on-call summary', '0 16 * * 5', 'Summarise the on-call week: pages, incidents and open follow-ups.', 0],
];

const HOOKS = [
  ['github-ci', 'Failed CI runs on main', 'workflow_run', 'CI run {{payload.workflow_run.name}} finished with {{payload.workflow_run.conclusion}}. Find the failing step and tell me the cause.', 'token'],
  ['pagerduty', 'Incidents from PagerDuty', 'incident.triggered', 'Incident {{payload.event.data.title}} was triggered. Check the service health and post what you find.', 'hmac'],
  ['grafana-alerts', 'Alerts from Grafana', null, null, 'token'],
];

// Per million tokens: input, output, cache read.
const MODELS = [['claude-sonnet-4-5', 3, 15, 0.3], ['claude-haiku-4-5', 1, 5, 0.1]];
const KINDS = [['chat', 0.55], ['cron', 0.2], ['heartbeat', 0.12], ['webhook', 0.13]];

export function seed(file) {
  const db = new DatabaseSync(file);
  const rnd = random(7);
  const now = Date.now();
  const { id: agentId, userId } = db.prepare('select id, userId from agent_workspaces').get();
  db.prepare('update agent_workspaces set name = ? where id = ?').run('Atlas', agentId);

  const threadIds = [];
  for (const [title, hoursAgo, ask, answer] of THREADS) {
    const at = now - hoursAgo * HOUR;
    const id = randomUUID();
    threadIds.push(id);
    db.prepare('insert into conversation_threads (id, agentId, userId, title, threadSource, createdAt, updatedAt) values (?,?,?,?,?,?,?)')
      .run(id, agentId, userId, title, 'DATABASE', at, at);
    [['USER', ask], ['AGENT', answer]].forEach(([role, text], i) => {
      db.prepare('insert into conversation_messages (id, threadId, role, content, triggeredBy, createdAt) values (?,?,?,?,?,?)')
        .run(randomUUID(), id, role, text, 'USER_INPUT', at + i * 2 * 60e3);
    });
  }

  TASKS.forEach(([name, schedule, instruction, active], i) => {
    const at = now - (10 + i) * DAY;
    db.prepare('insert into cron_tasks (id, agentId, userId, name, schedule, instruction, isActive, lastRunAt, nextRunAt, deliverTo, createdAt, updatedAt) values (?,?,?,?,?,?,?,?,?,?,?,?)')
      .run(randomUUID(), agentId, userId, name, schedule, instruction, active, now - (5 + i * 7) * HOUR, active ? now + (3 + i * 9) * HOUR : null, 'chat', at, at);
  });

  HOOKS.forEach(([name, description, events, prompt, auth], i) => {
    const at = now - (20 - i) * DAY;
    db.prepare('insert into webhook_subscriptions (id, agentId, name, description, events, prompt, deliverTo, deliverOnly, isActive, authType, authHeader, secret, createdAt, updatedAt) values (?,?,?,?,?,?,?,?,?,?,?,?,?,?)')
      .run(randomUUID(), agentId, name, description, events, prompt, 'chat', 0, 1, auth, auth === 'hmac' ? 'X-Hub-Signature-256' : 'Authorization', `demo-secret-${name}`, at, at);
  });
  for (let i = 0; i < 14; i++) {
    const at = now - rnd.int(1, 240) * HOUR - rnd.int(0, 59) * 60e3;
    const [name, event] = rnd.pick([['github-ci', 'workflow_run'], ['pagerduty', 'incident.triggered'], ['grafana-alerts', 'alert']]);
    const status = rnd.pick(['completed', 'completed', 'completed', 'completed', 'completed', 'failed', 'delivered']);
    db.prepare('insert into webhook_runs (id, agentId, name, event, status, error, createdAt, finishedAt) values (?,?,?,?,?,?,?,?)')
      .run(randomUUID(), agentId, name, event, status, status === 'failed' ? 'The model call timed out.' : null, at, at + rnd.int(20, 140) * 1e3);
  }

  // 60 days of model calls at about $3-10 a day, fewer on weekends.
  const insert = db.prepare('insert into llm_calls (id, agentId, purpose, model, threadId, sourceKind, totalTokens, inputTokens, outputTokens, cacheReadTokens, noCacheTokens, costMicroUsd, costSource, createdAt, bucket) values (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)');
  for (let d = 0; d < 60; d++) {
    const day = now - d * DAY;
    const weekend = [0, 6].includes(new Date(day).getUTCDay());
    const calls = weekend ? rnd.int(20, 45) : rnd.int(45, 110);
    for (let c = 0; c < calls; c++) {
      const r = rnd.next();
      let acc = 0;
      const [kind] = KINDS.find(([, share]) => (acc += share) >= r) ?? KINDS[0];
      const [model, pin, pout, pcache] = rnd.next() < 0.85 ? MODELS[0] : MODELS[1];
      const input = rnd.int(4000, 20000);
      const cache = rnd.int(30000, 120000);
      const output = rnd.int(300, 3000);
      const at = day - rnd.int(0, 1439) * 60e3;
      const thread = kind === 'chat' ? threadIds[Math.min(Math.floor(rnd.next() ** 2 * threadIds.length), threadIds.length - 1)] : null;
      insert.run(randomUUID(), agentId, kind, model, thread, kind, input + cache + output, input + cache, output, cache, input,
        Math.round(input * pin + output * pout + cache * pcache), 'catalog', at, at - (at % (15 * 60e3)));
    }
  }
  db.close();
}
