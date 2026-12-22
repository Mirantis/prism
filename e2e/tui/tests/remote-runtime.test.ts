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
import { runtimeRequest, setupRuntime, type RuntimeTestEnv } from '../setup';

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
let projectDir: string;
let session: TuiSession | undefined;
let seededThreadId: string;

function startRemotePrism(args: string[] = []): TuiSession {
  return startPrism({
    env: { ...env.prismEnv, PRISM_HTTP_URL: proxy.url },
    runtime: env.runtime,
    cwd: projectDir,
    args,
  });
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
  });

  Scenario('A new conversation records no folder, and the header shows none', ({ When, Then, And }) => {
    When('I start prism in a project folder against an agent on another machine', async () => {
      session = startRemotePrism();
      await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });
    Then('the new conversation has no folder', async () => {
      let threads: ThreadRow[] = [];
      for (let i = 0; i < 60 && threads.length === 0; i++) {
        threads = await runtimeRequest<ThreadRow[]>(env.port, 'GET', '/threads');
        if (threads.length === 0) await sleep(250);
      }
      expect(threads).toHaveLength(1);
      expect(threads[0].workspaceRoot ?? null).toBeNull();
    });
    And('the header does not show the project folder', async () => {
      const folder = basename(projectDir);
      for (let i = 0; i < 20 && session!.screen().includes(folder); i++) await sleep(250);
      expect(session!.screen()).not.toContain(folder);
    });
  });

  Scenario("--continue opens the agent's most recently updated conversation", ({ Given, When, Then }) => {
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
