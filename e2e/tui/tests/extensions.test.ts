/**
 * Extensions through the `prism` binary: `prism extension install`, `list` and
 * `uninstall`, the `/extensions` panel, an extension's slash command run from
 * the composer, and the reason a hook gave for refusing a message.
 *
 * The runtime boots with PRISM_DATA_DIR pointed at a temp dir, so the installed
 * extension stays out of the developer's own data dir. The example extensions
 * are the release builds of `extensions/examples/hello-command` and
 * `extensions/examples/house-rules`.
 *
 * Written with @amiceli/vitest-cucumber (features/extensions.feature).
 */

import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, KEYS, type TuiSession } from '../harness';
import { setupRuntime, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/extensions.feature'), 'utf8'),
);

const EXAMPLES = join(import.meta.dirname, '../../../extensions/target/wasm32-wasip2/release');
const HELLO_WASM = join(EXAMPLES, 'hello_command.wasm');
const HOUSE_RULES_WASM = join(EXAMPLES, 'house_rules.wasm');

let env: RuntimeTestEnv;
let dataDir: string;
/** The TUI, once a step opens it. */
let session: TuiSession | null = null;
/** The last `prism extension …` run. */
let command: TuiSession | null = null;

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

function runCli(args: string[]): void {
  command = startPrism({ env: env.prismEnv, runtime: env.runtime, args });
}

async function openTui(): Promise<TuiSession> {
  if (session) return session;
  session = startPrism({ env: env.prismEnv, runtime: env.runtime });
  await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
  return session;
}

/**
 * Type a command line and submit it. The trailing space closes the slash popup,
 * so one Enter runs the command; the Enter-completes path is covered by
 * slash-commands.test.ts.
 */
async function dispatch(line: string): Promise<void> {
  const tui = await openTui();
  tui.send(line + ' ');
  await sleep(300);
  tui.send(KEYS.ENTER);
}

describeFeature(
  feature,
  ({ BeforeAllScenarios, AfterAllScenarios, AfterEachScenario, Scenario, defineSteps }) => {
    BeforeAllScenarios(async () => {
      for (const wasm of [HELLO_WASM, HOUSE_RULES_WASM]) {
        if (!existsSync(wasm)) {
          throw new Error(
            `${wasm} is missing. Build it with \`cargo build --release --target wasm32-wasip2\` in extensions/.`,
          );
        }
      }
      dataDir = mkdtempSync(join(tmpdir(), 'tui-e2e-extensions-'));
      env = await setupRuntime({ runtimeEnvOverrides: { PRISM_DATA_DIR: dataDir } });
    });
    AfterAllScenarios(async () => {
      await env.cleanup();
      rmSync(dataDir, { recursive: true, force: true });
    });
    AfterEachScenario(async () => {
      if (session) await session.stop();
      if (command) await command.stop();
      session = null;
      command = null;
    });

    defineSteps(({ Step }) => {
      Step('I run {string} with the hello-command example', (_ctx, line: string) => {
        runCli([...line.split(' ').slice(1), HELLO_WASM]);
      });
      Step('I run {string} with the house-rules example', (_ctx, line: string) => {
        runCli([...line.split(' ').slice(1), HOUSE_RULES_WASM]);
      });
      Step('I run {string}', async (_ctx, line: string) => {
        if (line.startsWith('prism ')) {
          runCli(line.split(' ').slice(1));
          return;
        }
        await dispatch(line);
      });
      Step('the command prints {string} and exits {int}', async (_ctx, text: string, code: number) => {
        await command!.waitForFrame(text, 30_000);
        expect(await command!.waitForExit(10_000)).toBe(code);
      });
      Step('I type {string} and press Enter once', async (_ctx, name: string) => {
        // No trailing space: the popup stays open on the extension's row, and
        // Enter on its full name runs it.
        const tui = await openTui();
        tui.send(name);
        await tui.waitForFrame(new RegExp(`▸\\s*${name}\\s`), 15_000);
        tui.send(KEYS.ENTER);
      });
      Step('I open the extensions panel', async () => {
        await dispatch('/extensions');
      });
      Step('I close the panel', async () => {
        session!.send(KEYS.ESC);
        await sleep(500);
      });
      Step('I see {string}', async (_ctx, text: string) => {
        await session!.waitForFrame(text, 15_000);
      });
    });

    Scenario('an extension installed from the command line runs its command in the TUI', () => {
      // Covered by the shared steps.
    });

    Scenario("the TUI lists an extension's hooks and shows why it refused a message", () => {
      // Covered by the shared steps.
    });
  },
);
