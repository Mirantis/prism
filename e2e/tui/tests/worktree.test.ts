/**
 * `prism --worktree <name>` against a real runtime, in a real repository: the
 * runtime opens the worktree, the new thread is rooted in it, and a Ctrl+C exit
 * removes it or asks first. No model call is made.
 */

import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import Database from 'better-sqlite3';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, KEYS, type TuiSession } from '../harness';
import { setupRuntime, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/worktree.feature'), 'utf8'),
);

function git(cwd: string, ...args: string[]): string {
  return execFileSync('git', args, {
    cwd,
    encoding: 'utf8',
    env: {
      ...process.env,
      GIT_AUTHOR_NAME: 'Test',
      GIT_AUTHOR_EMAIL: 'test@example.com',
      GIT_COMMITTER_NAME: 'Test',
      GIT_COMMITTER_EMAIL: 'test@example.com',
    },
  });
}

/** Newest (non-Slack) database thread's persisted workspace root. */
function latestThreadWorkspaceRoot(dbPath: string): string | null {
  const db = new Database(dbPath, { readonly: true });
  db.pragma('busy_timeout = 2000');
  try {
    const row = db
      .prepare(
        'SELECT workspaceRoot FROM conversation_threads ' +
          'WHERE externalThreadId IS NULL ORDER BY createdAt DESC LIMIT 1',
      )
      .get() as { workspaceRoot: string | null } | undefined;
    return row?.workspaceRoot ?? null;
  } finally {
    db.close();
  }
}

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

let env: RuntimeTestEnv;
let session: TuiSession;
let second: TuiSession | undefined;
let repo: string;

const worktreePath = (name: string) => join(repo, '.prism', 'worktrees', name);

describeFeature(feature, ({ BeforeAllScenarios, AfterAllScenarios, AfterEachScenario, Scenario }) => {
  BeforeAllScenarios(async () => {
    env = await setupRuntime();
  });
  AfterAllScenarios(async () => {
    await env.cleanup();
  });
  AfterEachScenario(async () => {
    await session?.stop();
    await second?.stop();
    second = undefined;
    rmSync(repo, { recursive: true, force: true });
  });

  const givenRepository = () => {
    repo = realpathSync(mkdtempSync(join(tmpdir(), 'tui-worktree-')));
    git(repo, 'init', '-q');
    writeFileSync(join(repo, '.gitignore'), '.env\n');
    writeFileSync(join(repo, '.worktreeinclude'), '.env\n');
    git(repo, 'add', '.');
    git(repo, 'commit', '-q', '-m', 'init');
    writeFileSync(join(repo, '.env'), 'EXAMPLE=1\n');
  };

  const startInWorktree = async (name: string) => {
    session = startPrism({ env: env.prismEnv, runtime: env.runtime, cwd: repo, args: ['--worktree', name] });
    await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
  };

  Scenario('An unchanged worktree is removed on exit', ({ Given, When, Then, And }) => {
    Given('a git repository whose .worktreeinclude names its gitignored .env', givenRepository);
    When('I start prism with --worktree e2e-clean in the repository', () => startInWorktree('e2e-clean'));
    Then('the new conversation is rooted in the worktree e2e-clean', async () => {
      // The thread is created after the first frame, so the row is polled for.
      let root: string | null = null;
      for (let i = 0; i < 60 && root !== worktreePath('e2e-clean'); i++) {
        root = latestThreadWorkspaceRoot(env.dbPath);
        if (root !== worktreePath('e2e-clean')) await sleep(250);
      }
      expect(root).toBe(worktreePath('e2e-clean'));
    });
    And('the worktree e2e-clean is on branch worktree-e2e-clean with a copy of .env', () => {
      expect(git(worktreePath('e2e-clean'), 'branch', '--show-current').trim()).toBe('worktree-e2e-clean');
      expect(readFileSync(join(worktreePath('e2e-clean'), '.env'), 'utf8')).toBe('EXAMPLE=1\n');
    });
    When('I press Ctrl+C', () => {
      session.send(KEYS.CTRL_C);
    });
    Then('the CLI prints that it removed the worktree and exits with code 0', async () => {
      await session.waitForFrame(/Removed worktree .*e2e-clean and branch worktree-e2e-clean\./, 20_000);
      expect(await session.waitForExit(20_000)).toBe(0);
    });
    And('the worktree e2e-clean and its branch are gone', () => {
      expect(existsSync(worktreePath('e2e-clean'))).toBe(false);
      expect(git(repo, 'branch', '--list', 'worktree-e2e-clean')).toBe('');
    });
  });

  Scenario('A changed worktree is kept when I answer no', ({ Given, When, Then, And }) => {
    Given('a git repository whose .worktreeinclude names its gitignored .env', givenRepository);
    When('I start prism with --worktree e2e-kept in the repository', () => startInWorktree('e2e-kept'));
    And('I add a new file to the worktree e2e-kept', () => {
      writeFileSync(join(worktreePath('e2e-kept'), 'draft.txt'), 'work in progress\n');
    });
    And('I press Ctrl+C', () => {
      session.send(KEYS.CTRL_C);
    });
    Then('the CLI names the change and asks whether to remove the worktree', async () => {
      await session.waitForFrame(/1 uncommitted file/, 20_000);
      await session.waitForFrame(/Remove worktree .*e2e-kept and branch worktree-e2e-kept\? \[y\/N\]/, 20_000);
    });
    When('I answer no', () => {
      session.send(`n${KEYS.ENTER}`);
    });
    Then('the CLI prints that it kept the worktree and exits with code 0', async () => {
      await session.waitForFrame(/Kept worktree .*e2e-kept on branch worktree-e2e-kept\./, 20_000);
      expect(await session.waitForExit(20_000)).toBe(0);
    });
    And('the worktree e2e-kept still holds the new file', () => {
      expect(readFileSync(join(worktreePath('e2e-kept'), 'draft.txt'), 'utf8')).toBe('work in progress\n');
    });
  });

  Scenario('A worktree this session did not create is kept on exit', ({ Given, When, Then, And }) => {
    Given('a git repository whose .worktreeinclude names its gitignored .env', givenRepository);
    And('the repository already has the worktree e2e-shared', () => {
      git(repo, 'worktree', 'add', '-q', '-b', 'worktree-e2e-shared', worktreePath('e2e-shared'));
    });
    When('I start prism with --worktree e2e-shared in the repository', () => startInWorktree('e2e-shared'));
    And('I press Ctrl+C', () => {
      session.send(KEYS.CTRL_C);
    });
    Then('the CLI prints that it kept the reused worktree and exits with code 0', async () => {
      await session.waitForFrame(/Kept worktree .*e2e-shared on branch worktree-e2e-shared, which this session reused\./, 20_000);
      expect(await session.waitForExit(20_000)).toBe(0);
    });
    And('the worktree e2e-shared still exists', () => {
      expect(git(worktreePath('e2e-shared'), 'branch', '--show-current').trim()).toBe('worktree-e2e-shared');
    });
  });

  Scenario('A worktree another open session reuses is kept when its creator exits', ({ Given, When, Then, And }) => {
    Given('a git repository whose .worktreeinclude names its gitignored .env', givenRepository);
    When('I start prism with --worktree e2e-two in the repository', () => startInWorktree('e2e-two'));
    And('I start a second prism with --worktree e2e-two in the repository', async () => {
      second = startPrism({ env: env.prismEnv, runtime: env.runtime, cwd: repo, args: ['--worktree', 'e2e-two'] });
      await second.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });
    And('the second session adds a new file to the worktree e2e-two', () => {
      writeFileSync(join(worktreePath('e2e-two'), 'draft.txt'), 'second session work\n');
    });
    And('I press Ctrl+C in the first session', () => {
      session.send(KEYS.CTRL_C);
    });
    Then('the first CLI prints that another session uses the worktree and exits with code 0', async () => {
      await session.waitForFrame(/Kept worktree .*e2e-two on branch worktree-e2e-two: another prism session is using it\./, 20_000);
      expect(await session.waitForExit(20_000)).toBe(0);
    });
    And('the worktree e2e-two still holds the new file', () => {
      expect(readFileSync(join(worktreePath('e2e-two'), 'draft.txt'), 'utf8')).toBe('second session work\n');
    });
  });

  Scenario('A worktree another session opens while the exit question waits is kept', ({ Given, When, Then, And }) => {
    Given('a git repository whose .worktreeinclude names its gitignored .env', givenRepository);
    When('I start prism with --worktree e2e-late in the repository', () => startInWorktree('e2e-late'));
    And('I add a new file to the worktree e2e-late', () => {
      writeFileSync(join(worktreePath('e2e-late'), 'draft.txt'), 'work in progress\n');
    });
    And('I press Ctrl+C', () => {
      session.send(KEYS.CTRL_C);
    });
    Then('the CLI names the change and asks whether to remove the worktree e2e-late', async () => {
      await session.waitForFrame(/Remove worktree .*e2e-late and branch worktree-e2e-late\? \[y\/N\]/, 20_000);
    });
    When('I start a second prism with --worktree e2e-late in the repository', async () => {
      second = startPrism({ env: env.prismEnv, runtime: env.runtime, cwd: repo, args: ['--worktree', 'e2e-late'] });
      await second.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });
    And('I answer yes in the first session', () => {
      session.send(`y${KEYS.ENTER}`);
    });
    Then('the first CLI prints that another session uses the worktree e2e-late and exits with code 0', async () => {
      await session.waitForFrame(/Kept worktree .*e2e-late on branch worktree-e2e-late: another prism session is using it\./, 20_000);
      expect(await session.waitForExit(20_000)).toBe(0);
    });
    And('the worktree e2e-late still holds the new file', () => {
      expect(readFileSync(join(worktreePath('e2e-late'), 'draft.txt'), 'utf8')).toBe('work in progress\n');
    });
  });

  Scenario('A new worktree is removed when --continue finds no conversation', ({ Given, When, Then, And }) => {
    Given('a git repository whose .worktreeinclude names its gitignored .env', givenRepository);
    When('I start prism with --worktree e2e-continue --continue in the repository', () => {
      session = startPrism({
        env: env.prismEnv,
        runtime: env.runtime,
        cwd: repo,
        args: ['--worktree', 'e2e-continue', '--continue'],
      });
    });
    Then('the CLI prints that there is no conversation to continue and exits with code 1', async () => {
      await session.waitForFrame(/No conversation to continue/, BOOT_FRAME_TIMEOUT_MS);
      expect(await session.waitForExit(20_000)).toBe(1);
    });
    And('the worktree e2e-continue and its branch are gone', () => {
      expect(existsSync(worktreePath('e2e-continue'))).toBe(false);
      expect(git(repo, 'branch', '--list', 'worktree-e2e-continue')).toBe('');
    });
  });
});
