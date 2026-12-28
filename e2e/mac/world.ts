/** What a scenario of the Mac suite uses: a runtime with the scripted model, and the app that is connected to it. */

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import Database from 'better-sqlite3';
import { setupRuntime, type RuntimeTestEnv } from '../tui/setup';
import { MacApp, frontmostApp, type MacAppOptions } from './app';
import { ScriptedModel } from './scripted-model';

const REPO_ROOT = path.resolve(import.meta.dirname, '../..');

export class World {
  model!: ScriptedModel;
  runtime!: RuntimeTestEnv;
  /** Holds the app's settings and data. Each scenario has its own. */
  folder = '';
  app!: MacApp;
  private front = '';

  get address(): string {
    return `http://127.0.0.1:${this.runtime.port}`;
  }

  async start(env: Record<string, string> = {}): Promise<void> {
    this.model = await ScriptedModel.start();
    const data = fs.mkdtempSync(path.join(os.tmpdir(), 'mac-e2e-data-'));
    this.runtime = await setupRuntime({
      runtimeEnvOverrides: {
        ...withoutDotenv(),
        PRISM_DATA_DIR: data,
        LLM_PROVIDER: 'anthropic',
        ANTHROPIC_API_KEY: 'test',
        ANTHROPIC_BASE_URL: this.model.url,
        TOOL_RISK_GATE_MODE: 'off',
        DISABLE_UPDATER: '1',
        DO_NOT_TRACK: '1',
        ...env,
      },
    });
  }

  async stop(): Promise<void> {
    await this.runtime?.cleanup();
    this.model?.stop();
  }

  /** Opens the app for a new person, in a new conversation. */
  async open(options: Partial<MacAppOptions> = {}): Promise<void> {
    this.front = frontmostApp();
    this.folder = fs.mkdtempSync(path.join(os.tmpdir(), 'mac-e2e-'));
    await this.openAgain(options);
    await this.app.request('command', { id: 'new-conversation' });
    await this.app.newConversationOpens();
  }

  /** Opens the app with the settings and data that it had. */
  async openAgain(options: Partial<MacAppOptions> = {}): Promise<void> {
    this.app = await MacApp.start({ address: this.address, folder: this.folder, ...options });
    if (!('address' in options)) await this.app.wait({ id: 'connection', value: '' });
  }

  async close(): Promise<void> {
    this.model?.release();
    const app = this.app as MacApp | undefined;
    // A background run never comes to the front, whatever the scenario did.
    if (app && app.process.exitCode === null && app.process.signalCode === null) {
      const { active } = await app.tree();
      await app.kill();
      if (active) throw new Error(`Prism came to the front. ${this.front} was there before.`);
    }
    // An update that waits installs into this folder when the app ends.
    fs.rmSync(this.folder, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
  }

  settings(): Record<string, unknown> {
    return JSON.parse(fs.readFileSync(this.app.settingsFile, 'utf8')) as Record<string, unknown>;
  }

  /** Links a Slack channel, as its verification code does. */
  linkSlackChannel(name: string): string {
    const db = new Database(this.runtime.dbPath);
    try {
      const id = `C0${name.toUpperCase().replaceAll(/[^A-Z0-9]/g, '')}`;
      const now = Date.now();
      db.prepare(
        `INSERT OR IGNORE INTO slack_mappings (id, connectionId, agentId, lensUserId, slackChannelId, slackChannelName, createdAt, updatedAt)
         SELECT ?, 'T0E2EWORKSPACE', id, userId, ?, ?, ?, ? FROM agent_workspaces LIMIT 1`,
      ).run(`map-${id}`, id, name, now, now);
      return id;
    } finally {
      db.close();
    }
  }

  /** Stores what only the agent's own tools can store. */
  write(sql: string, ...values: unknown[]): void {
    const db = new Database(this.runtime.dbPath);
    try {
      db.prepare(sql).run(...values);
    } finally {
      db.close();
    }
  }

  /** One value from the runtime's database. */
  read<T>(sql: string, ...values: unknown[]): T | undefined {
    const db = new Database(this.runtime.dbPath, { readonly: true });
    try {
      return db.prepare(sql).pluck().get(...values) as T | undefined;
    } finally {
      db.close();
    }
  }
}

/** Every variable of a developer's `.env`, set to empty. The runtime reads that file itself, and an empty value wins over it. */
function withoutDotenv(): Record<string, string> {
  const names = ['.env', '.env.example'].flatMap((name) => {
    const file = path.join(REPO_ROOT, name);
    if (!fs.existsSync(file)) return [];
    return [...fs.readFileSync(file, 'utf8').matchAll(/^#?\s?([A-Z][A-Z0-9_]+)=/gm)].map((match) => match[1]!);
  });
  const own = new Set(['DATABASE_URL', 'PORT', 'NODE_ENV', 'AGENT_MESSAGES_PORT']);
  return Object.fromEntries(names.filter((name) => !own.has(name)).map((name) => [name, '']));
}
