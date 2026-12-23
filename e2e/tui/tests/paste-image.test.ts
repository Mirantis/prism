/**
 * Pasting an image into the composer. A bracketed paste of a PNG file's path
 * stages the file, and Ctrl+V stages the clipboard's image. A stub `xclip` and
 * a stub `osascript` first on the CLI's PATH stand for the clipboard on Linux and
 * macOS. The PTY answers the start-up probe as kitty, so a staged image shows as a
 * thumbnail. No scenario sends a message.
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { readFileSync } from 'node:fs';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, KEYS, type TuiSession } from '../harness';
import { setupRuntime, resetThread, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  readFileSync(path.join(import.meta.dirname, '../features/paste-image.feature'), 'utf8'),
);

// A 24×24 PNG, the one the inline-images scenario places.
const PNG_BASE64 =
  'iVBORw0KGgoAAAANSUhEUgAAABgAAAAYCAIAAABvFaqvAAAAH0lEQVR4nGNQTX5NFcQwatCoQaMGjRo0atCoQQNvEABZoULu4chlggAAAABJRU5ErkJggg==';
// A picture the CLI stores in the terminal, with its id.
const STORED = /\x1b_Ga=T,U=1,i=(\d+),c=\d+,r=\d+,f=32,s=\d+,v=\d+,o=z,q=2,m=[01];/;
const CTRL_V = '\x16';

let env: RuntimeTestEnv;
let session: TuiSession | undefined;
let dir: string;
let pngPath: string;
let clipboardBin: string;
/** How much output the CLI had written when the paste was sent. */
let beforePaste = 0;

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

/** Stub clipboard programs that run `script`: `xclip` prints the image, `osascript` writes it to a file. */
function stubClipboard(script: string): void {
  const stub = (name: string, body: string) =>
    fs.writeFileSync(path.join(clipboardBin, name), `#!/bin/sh\n${body}\n`, { mode: 0o755 });
  stub('xclip', script);
  stub('osascript', `{ ${script}; } > "$PRISM_PASTE_PATH"`);
}

/** The PNG file's path as a terminal pastes a dropped file: bracketed, with the space escaped. */
function pastedPath(): string {
  return `\x1b[200~${pngPath.replace(/ /g, '\\ ')} \x1b[201~`;
}

async function expectStagedOnly(): Promise<void> {
  await session!.waitForFrame(/📎 Screen Shot\.png/, 15_000);
  expect(session!.screen()).not.toContain('prism-paste-e2e-');
}

function expectDraft(text: string): void {
  // The composer row holds the draft and nothing after it.
  expect(session!.screen()).toMatch(new RegExp(`› ${text}\\s*$`, 'm'));
  expect(session!.screen()).not.toContain('/detach to remove');
}

async function startKitty(): Promise<void> {
  session = startPrism({
    env: { ...env.prismEnv, PATH: `${clipboardBin}:${process.env.PATH}`, WAYLAND_DISPLAY: undefined, DISPLAY: ':0' },
    runtime: env.runtime,
    terminal: 'kitty',
  });
  await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
}

describeFeature(feature, ({ BeforeAllScenarios, AfterAllScenarios, BeforeEachScenario, AfterEachScenario, Scenario }) => {
  BeforeAllScenarios(async () => {
    env = await setupRuntime();
    dir = fs.mkdtempSync(path.join(os.tmpdir(), 'prism-paste-e2e-'));
    pngPath = path.join(dir, 'Screen Shot.png');
    fs.writeFileSync(pngPath, Buffer.from(PNG_BASE64, 'base64'));
    clipboardBin = path.join(dir, 'bin');
    fs.mkdirSync(clipboardBin);
  });
  AfterAllScenarios(async () => {
    await env.cleanup();
    fs.rmSync(dir, { recursive: true, force: true });
  });
  BeforeEachScenario(() => {
    resetThread(env.dbPath);
    stubClipboard('exit 1');
  });
  AfterEachScenario(async () => {
    await session?.stop();
    session = undefined;
  });

  Scenario('Pasting the path of an image stages it with a thumbnail', ({ Given, When, Then, And }) => {
    Given('the CLI runs in a kitty terminal', startKitty);
    When('I paste the path of a PNG file', () => {
      beforePaste = session!.rawOutput().length;
      session!.send(pastedPath());
    });
    Then('the file is staged without its path in the draft', expectStagedOnly);
    And('the CLI stores the thumbnail in the terminal', async () => {
      // The logo is stored at boot, so only output after the paste counts.
      const afterPaste = () => session!.rawOutput().slice(beforePaste);
      const deadline = Date.now() + 15_000;
      while (!STORED.test(afterPaste()) && Date.now() < deadline) await sleep(100);
      expect(afterPaste()).toMatch(STORED);
      // Each placeholder row is coloured with the id the thumbnail was stored under.
      const id = Number(STORED.exec(afterPaste())![1]);
      const color = `\x1b[38;2;${(id >> 16) & 0xff};${(id >> 8) & 0xff};${id & 0xff}m\u{10EEEE}`;
      while (!afterPaste().includes(color) && Date.now() < deadline) await sleep(100);
      expect(afterPaste()).toContain(color);
    });
    When('I run {string}', async (_ctx, command: string) => {
      session!.send(command);
      await sleep(200);
      session!.send(KEYS.ENTER);
    });
    Then('no file is staged', async () => {
      await session!.waitForFrame(/Removed 1 staged file/, 15_000);
      expect(session!.screen()).not.toContain('/detach to remove');
    });
  });

  Scenario('A pasted path that arrives in two reads stages the image', ({ Given, When, Then }) => {
    Given('the CLI runs in a kitty terminal', startKitty);
    When('I paste the path of a PNG file in two parts', async () => {
      const paste = pastedPath();
      session!.send(paste.slice(0, 20));
      await sleep(200);
      session!.send(paste.slice(20));
    });
    Then('the file is staged without its path in the draft', expectStagedOnly);
  });

  Scenario('A path pasted into a draft stays text', ({ Given, When, And, Then }) => {
    Given('the CLI runs in a kitty terminal', startKitty);
    When('I type {string}', async (_ctx, text: string) => {
      session!.send(text);
      await session!.waitForFrame(`› ${text}`, 5_000);
    });
    And('I paste the path of a PNG file', () => {
      session!.send(pastedPath());
    });
    Then('the draft holds the path and no file is staged', async () => {
      await session!.waitForFrame(/› resize\S*prism-paste-e2e-/, 5_000);
      await sleep(500);
      expect(session!.screen()).not.toContain('/detach to remove');
    });
  });

  Scenario('A message submitted while an image uploads waits for it', ({ Given, And, When, Then }) => {
    Given('the clipboard answers after a second that it holds no image', () => {
      stubClipboard('sleep 1; exit 1');
    });
    And('the CLI runs in a kitty terminal', startKitty);
    When('I type {string}', async (_ctx, text: string) => {
      session!.send(text);
      await session!.waitForFrame(`› ${text}`, 5_000);
    });
    And('I press Ctrl+V', () => {
      session!.send(CTRL_V);
    });
    And('I press Enter', async () => {
      await session!.waitForFrame('Uploading 1 file(s)', 5_000);
      session!.send(KEYS.ENTER);
    });
    Then('the CLI shows "Uploading 1 file(s), then your message sends"', async () => {
      await session!.waitForFrame('Uploading 1 file(s), then your message sends', 5_000);
    });
    And('the CLI shows "Your message was not sent."', async () => {
      await session!.waitForFrame('Your message was not sent.', 15_000);
    });
    And('the draft still reads {string}', (_ctx, text: string) => expectDraft(text));
  });

  Scenario('Ctrl+V stages the image on the clipboard', ({ Given, And, When, Then }) => {
    Given('the clipboard holds a PNG image', () => {
      stubClipboard(`cat '${pngPath}'`);
    });
    And('the CLI runs in a kitty terminal', startKitty);
    When('I press Ctrl+V', () => {
      session!.send(CTRL_V);
    });
    Then('{string} is staged', async (_ctx, name: string) => {
      await session!.waitForFrame(new RegExp(`Staged 📎 ${name.replace('.', '\\.')}`), 15_000);
      await session!.waitForFrame(/\/detach to remove/, 5_000);
    });
  });

  Scenario('Ctrl+V with no image on the clipboard says so and keeps the draft', ({ Given, And, When, Then }) => {
    Given('the clipboard holds no image', () => {
      stubClipboard('echo "Error: target image/png not available" >&2; exit 1');
    });
    And('the CLI runs in a kitty terminal', startKitty);
    When('I type {string}', async (_ctx, text: string) => {
      session!.send(text);
      await session!.waitForFrame(`› ${text}`, 5_000);
    });
    And('I press Ctrl+V', () => {
      session!.send(CTRL_V);
    });
    Then('the CLI shows {string}', async (_ctx, line: string) => {
      await session!.waitForFrame(line, 15_000);
    });
    And('the draft still reads {string}', (_ctx, text: string) => expectDraft(text));
  });
});
