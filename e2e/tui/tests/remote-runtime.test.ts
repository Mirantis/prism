/**
 * `prism` against an agent on another machine. A proxy in front of the real
 * runtime reports another host name, which is what such a runtime reports, and
 * passes every other request and the chat socket through.
 */

import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import Database from 'better-sqlite3';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, type TuiSession } from '../harness';
import { startRemoteRuntimeProxy, type RemoteRuntimeProxy } from '../remote-runtime-proxy';
import { findFreePort, runtimeRequest, setupRuntime, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/remote-runtime.feature'), 'utf8'),
);

const HISTORY_MARKER = 'remote-history-marker';

interface ThreadRow {
  id: string;
  workspaceRoot?: string | null;
}

function wipeThreads(dbPath: string): void {
  const db = new Database(dbPath);
  try {
    db.exec('DELETE FROM conversation_messages; DELETE FROM conversation_threads;');
  } finally {
    db.close();
  }
}

/** One stored agent reply in `threadId`, so the conversation shows it when opened. */
function seedMessage(dbPath: string, threadId: string, content: string): void {
  const db = new Database(dbPath);
  try {
    db.prepare(
      `INSERT INTO conversation_messages (id, threadId, role, content, triggeredBy, isCompacted, createdAt)
       SELECT ?, id, 'AGENT', ?, 'USER_INPUT', 0, createdAt
       FROM conversation_threads WHERE id = ?`,
    ).run(`msg-${threadId}`, content, threadId);
  } finally {
    db.close();
  }
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

let env: RuntimeTestEnv;
let proxy: RemoteRuntimeProxy;
let lateProxy: RemoteRuntimeProxy | undefined;
let projectDir: string;
let session: TuiSession | undefined;
let seededThreadId: string;

function startRemotePrism(args: string[] = [], url = proxy.url): TuiSession {
  return startPrism({
    env: { ...env.prismEnv, PRISM_HTTP_URL: url },
    runtime: env.runtime,
    cwd: projectDir,
    args,
  });
}

async function expectConversationWithoutFolder(): Promise<ThreadRow> {
  let threads: ThreadRow[] = [];
  for (let i = 0; i < 60 && threads.length === 0; i++) {
    threads = await runtimeRequest<ThreadRow[]>(env.port, 'GET', '/threads');
    if (threads.length === 0) await sleep(250);
  }
  expect(threads).toHaveLength(1);
  expect(threads[0].workspaceRoot ?? null).toBeNull();
  return threads[0];
}

async function expectHeaderWithoutFolder(): Promise<void> {
  const folder = basename(projectDir);
  for (let i = 0; i < 20 && session!.screen().includes(folder); i++) await sleep(250);
  expect(session!.screen()).not.toContain(folder);
}

describeFeature(feature, ({ BeforeAllScenarios, AfterAllScenarios, BeforeEachScenario, AfterEachScenario, Scenario }) => {
  BeforeAllScenarios(async () => {
    env = await setupRuntime();
    proxy = await startRemoteRuntimeProxy(env.port);
    projectDir = mkdtempSync(join(tmpdir(), 'tui-e2e-remote-'));
  });
  AfterAllScenarios(async () => {
    await proxy.close();
    await env.cleanup();
    rmSync(projectDir, { recursive: true, force: true });
  });
  BeforeEachScenario(() => {
    wipeThreads(env.dbPath);
  });
  AfterEachScenario(async () => {
    await session?.stop();
    session = undefined;
    await lateProxy?.close();
    lateProxy = undefined;
  });

  Scenario('A new conversation records no folder, and the header shows none', ({ When, Then, And }) => {
    let own: ThreadRow;
    let web: { id: string };
    When('I start prism in a project folder against an agent on another machine', async () => {
      session = startRemotePrism();
      await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });
    Then('the new conversation has no folder', async () => {
      own = await expectConversationWithoutFolder();
    });
    And('the header does not show the project folder', expectHeaderWithoutFolder);
    When('I start a new conversation in the web UI before I send a message in prism', async () => {
      const me = await runtimeRequest<{ agentId: string; userId: string }>(env.port, 'GET', '/agents/me');
      web = await runtimeRequest<{ id: string }>(env.port, 'POST', '/agents/threads', {
        agentId: me.agentId,
        userId: me.userId,
      });
    });
    Then('the web UI gets a conversation of its own', () => {
      expect(web.id).toBeTruthy();
      expect(web.id).not.toBe(own.id);
    });
  });

  Scenario('prism starts before the agent is up', ({ When, And, Then }) => {
    let port: number;
    When('I start prism in a project folder before the agent on another machine is up', async () => {
      port = await findFreePort([env.port]);
      session = startRemotePrism([], `http://127.0.0.1:${port}`);
      await session.waitForFrame(new RegExp(basename(projectDir)), BOOT_FRAME_TIMEOUT_MS);
    });
    And('the agent comes up', async () => {
      lateProxy = await startRemoteRuntimeProxy(env.port, port);
    });
    Then('the new conversation has no folder', async () => {
      await expectConversationWithoutFolder();
    });
    And('the header does not show the project folder', expectHeaderWithoutFolder);
  });

  Scenario("--continue opens the agent's most recently updated conversation", ({ Given, When, Then, And }) => {
    Given('the agent has a conversation started in another folder', async () => {
      ({ threadId: seededThreadId } = await runtimeRequest<{ threadId: string }>(env.port, 'POST', '/threads', {
        workspaceRoot: '/elsewhere/example-product',
      }));
      seedMessage(env.dbPath, seededThreadId, HISTORY_MARKER);
    });
    When('I start prism with --continue in a project folder against an agent on another machine', () => {
      session = startRemotePrism(['--continue']);
    });
    Then('that conversation becomes the active conversation', async () => {
      await session!.waitForFrame(new RegExp(HISTORY_MARKER), BOOT_FRAME_TIMEOUT_MS);
    });
    And('no frame showed the project folder', () => {
      expect(session!.output()).not.toContain(basename(projectDir));
    });
  });

  Scenario('--worktree is refused', ({ When, Then }) => {
    When('I start prism with --worktree in a project folder against an agent on another machine', () => {
      session = startRemotePrism(['--worktree', 'e2e-remote']);
    });
    Then('the CLI prints that an agent on another machine cannot use --worktree and exits with code 1', async () => {
      await session!.waitForFrame(/An agent on another machine cannot use --worktree\./, BOOT_FRAME_TIMEOUT_MS);
      expect(await session!.waitForExit(20_000)).toBe(1);
    });
  });
});
