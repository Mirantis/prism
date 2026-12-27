/**
 * Prism for Mac as a process that a test controls.
 *
 * The app runs in the background: it has no window on a display, no Dock icon and no sound, and it never takes the front
 * place. A test reads and uses it through the automation socket, one JSON line for each request
 * (`mac/Sources/PrismApp/Automation/AutomationServer.swift`).
 */

import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

const REPO_ROOT = path.resolve(import.meta.dirname, '../..');

/** The app that the suite starts, with its automation socket. `PRISM_MAC_APP` names another build. */
export const MAC_APP = process.env.PRISM_MAC_APP || path.join(REPO_ROOT, 'dist-mac-automation', 'Prism.app');

export interface Control { id: string; label: string; value?: string; disabled?: boolean; readOnly?: boolean; outOfView?: boolean }
export interface Row { id: string; speaker: string; text: string; visible: boolean; actions: Array<{ id: string; label: string }> }
export interface Window { title: string; subtitle: string; controls: Control[]; rows: Row[] }
export interface Tree {
  windows: Window[];
  opened: string[];
  state: string;
  signals: Array<{ kind: string; thread: string; text: string }>;
  active: boolean;
  /** Whether a window is on a display, where the person would see it. */
  onDisplay: boolean;
}

export interface MacAppOptions {
  /** The address of the runtime. Without it, the app uses its settings file. */
  address?: string;
  /** Holds the settings file and the app's data. A second app with the same folder continues where the first ended. */
  folder: string;
  env?: Record<string, string>;
  bundle?: string;
}

export class MacApp {
  private lines: Array<(line: string) => void> = [];
  private buffer = '';
  private output = '';

  private constructor(
    readonly process: ChildProcess,
    private readonly socket: net.Socket,
    readonly settingsFile: string,
  ) {
    socket.on('data', (data) => {
      this.buffer += data.toString();
      for (let end = this.buffer.indexOf('\n'); end >= 0; end = this.buffer.indexOf('\n')) {
        this.lines.shift()?.(this.buffer.slice(0, end));
        this.buffer = this.buffer.slice(end + 1);
      }
    });
    socket.on('error', () => {});
  }

  static async start(options: MacAppOptions): Promise<MacApp> {
    const bundle = options.bundle ?? MAC_APP;
    if (!fs.existsSync(bundle)) {
      throw new Error(`${bundle} does not exist. Build it with \`AUTOMATION=1 SKIP_ARCHIVE=1 scripts/build-mac-app.sh\`.`);
    }
    fs.mkdirSync(options.folder, { recursive: true });
    const settingsFile = path.join(options.folder, 'settings.json');
    if (!fs.existsSync(settingsFile)) fs.writeFileSync(settingsFile, '{}\n');
    // A Unix socket's path has a limit of 104 characters, which the temp dir of macOS almost uses up.
    const socketPath = path.join('/tmp', `prism-e2e-${process.pid}-${Math.random().toString(36).slice(2, 8)}.sock`);
    const child = spawn(path.join(bundle, 'Contents/MacOS/Prism'), [], {
      env: {
        HOME: os.homedir(),
        PATH: process.env.PATH,
        TMPDIR: process.env.TMPDIR,
        PRISM_AUTOMATION: socketPath,
        PRISM_SETTINGS: settingsFile,
        PRISM_APP_DATA: path.join(options.folder, 'data'),
        ...(options.address ? { PRISM_HTTP_URL: options.address } : {}),
        ...options.env,
      },
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const socket = await connect(socketPath, child);
    fs.rmSync(socketPath, { force: true });
    const app = new MacApp(child, socket, settingsFile);
    child.stderr?.on('data', (data: Buffer) => (app.output += data.toString()));
    return app;
  }

  async request<T = unknown>(op: string, fields: Record<string, unknown> = {}): Promise<T> {
    if (this.process.exitCode !== null) throw new Error(`Prism ended with code ${this.process.exitCode}.\n${this.output}`);
    const line = await new Promise<string>((resolve, reject) => {
      this.lines.push(resolve);
      this.socket.once('close', () => reject(new Error(`Prism ended.\n${this.output}`)));
      this.socket.write(`${JSON.stringify({ op, ...fields })}\n`);
    });
    this.socket.removeAllListeners('close');
    const answer = JSON.parse(line) as { ok: boolean; result: T; error?: string };
    if (!answer.ok) throw new Error(`${answer.error}\n${op === 'tree' ? '' : describe(await this.tree())}`);
    return answer.result;
  }

  /** What every window shows. It fails when a window is on a display, since a test never shows the person anything. */
  async tree(): Promise<Tree> {
    const tree = await this.request<Tree>('tree');
    if (tree.onDisplay) throw new Error('A window of Prism is on a display.');
    return tree;
  }

  /** Waits for a text, or for the control with an id. */
  async wait(what: { text?: string; id?: string; value?: string; enabled?: boolean; gone?: boolean }, seconds = 15): Promise<void> {
    await this.request('wait', { ...what, seconds });
  }

  /** Waits for a condition on what the app shows. */
  async until(what: string, test: (tree: Tree) => boolean, seconds = 15): Promise<void> {
    const end = Date.now() + seconds * 1000;
    for (;;) {
      const tree = await this.tree();
      if (test(tree)) return;
      if (Date.now() > end) throw new Error(`Not in time: ${what}\n${describe(tree)}`);
      await new Promise((resolve) => setTimeout(resolve, 40));
    }
  }

  /** The control or the button of a message with a label, or with an id, in the newest window that has it. */
  async control(name: string, seconds = 15): Promise<Control> {
    const find = (tree: Tree): Control[] =>
      [...tree.windows]
        .reverse()
        .flatMap((window) => [...window.controls, ...window.rows.flatMap((row) => row.actions)])
        .filter((item: Control) => !item.readOnly && (item.label === name || item.id === name));
    await this.until(`“${name}” shows and can be used`, (tree) => find(tree).some((item) => !item.disabled), seconds);
    return find(await this.tree()).find((item) => !item.disabled)!;
  }

  async press(name: string): Promise<void> {
    await this.request('press', { id: (await this.control(name)).id });
  }

  async fill(name: string, text: string): Promise<void> {
    await this.request('fill', { id: (await this.control(name)).id, text });
  }

  async send(text: string): Promise<void> {
    await this.request('fill', { id: 'composer', text });
    await this.wait({ id: 'send', enabled: true });
    await this.request('press', { id: 'send' });
  }

  /** Waits for the empty conversation that the runtime made. */
  newConversationOpens(): Promise<void> {
    return this.until('an empty conversation', (tree) => tree.windows.some((window) => window.rows.length === 0 && window.controls.some((item) => item.id.startsWith('thread:') && item.value === 'selected')));
  }

  /** Quits as ⌘Q does, and waits for the end of the process. */
  async quit(): Promise<void> {
    const ended = this.ended();
    void this.request('quit').catch(() => {});
    await ended;
  }

  /** Ends the process at once, as a crash does. */
  async kill(): Promise<void> {
    const ended = this.ended();
    this.process.kill('SIGKILL');
    await ended;
  }

  private ended(): Promise<void> {
    if (this.process.exitCode !== null || this.process.signalCode !== null) return Promise.resolve();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('Prism did not quit in 10 s.')), 10_000);
      this.process.once('exit', () => {
        clearTimeout(timer);
        resolve();
      });
    });
  }
}

async function connect(socketPath: string, child: ChildProcess): Promise<net.Socket> {
  const end = Date.now() + 30_000;
  for (;;) {
    const socket = await new Promise<net.Socket | null>((resolve) => {
      const client = net.connect(socketPath, () => resolve(client));
      client.once('error', () => resolve(null));
    });
    if (socket) return socket;
    if (child.exitCode !== null || Date.now() > end) throw new Error(`Prism did not start (code ${child.exitCode}).`);
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
}

/** What the app shows, for the message of a failed step. */
export function describe(tree: Tree): string {
  return tree.windows
    .map((window) =>
      [
        `[${window.title}] ${window.subtitle}`,
        ...window.controls.map((item) => `  ${item.id} | ${item.label} | ${item.value ?? ''}${item.disabled ? ' | off' : ''}`),
        ...window.rows.map((row) => `  - ${row.speaker}: ${row.text.slice(0, 200).replaceAll('\n', ' / ')} ${row.actions.map((action) => `[${action.label}]`).join(' ')}`),
      ].join('\n'),
    )
    .join('\n');
}

/** The name of the app that has the front place on this Mac. */
export function frontmostApp(): string {
  return execFileSync('/usr/bin/lsappinfo', ['front'], { encoding: 'utf8' }).trim();
}
