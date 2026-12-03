/**
 * The `/theme` picker, its live preview, the custom theme editor and the themes
 * folder, through a real PTY. Each scenario runs the CLI with a home of its own,
 * so `~/.prism/settings.json` and `~/.prism/themes/` start empty. A named theme
 * sets the terminal's background with OSC 11, so the raw output shows which theme
 * is on screen.
 */

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { expect, vi } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, KEYS, startPrism, type TuiSession } from '../harness';
import { setupRuntime, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  fs.readFileSync(path.join(import.meta.dirname, '../features/themes.feature'), 'utf8'),
);

const END = '\x1b[F';
const RESET_COLORS = '\x1b]111\x1b\\\x1b]110\x1b\\';

let env: RuntimeTestEnv;
let session: TuiSession;
let home: string;

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

// One key per write, with a pause, so each key reads the screen the last one left.
async function press(...keys: string[]): Promise<void> {
  for (const key of keys) {
    session.send(key);
    await sleep(150);
  }
}

async function start(): Promise<void> {
  session = startPrism({ env: { ...env.prismEnv, HOME: home }, runtime: env.runtime });
  await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
}

async function restart(): Promise<void> {
  await session.stop();
  await start();
}

async function waitForRaw(sequence: string): Promise<void> {
  await vi.waitFor(() => expect(session.rawOutput()).toContain(sequence), {
    timeout: 10_000,
    interval: 50,
  });
}

const prismDir = () => path.join(home, '.prism');
const settingsPath = () => path.join(prismDir(), 'settings.json');
const readJson = (file: string) => JSON.parse(fs.readFileSync(file, 'utf8'));

async function openPicker(): Promise<void> {
  // The trailing space closes the slash popup, so one Enter runs the command.
  session.send('/theme ');
  await sleep(300);
  await session.sendUntilFrame(KEYS.ENTER, 'Auto (match terminal)');
}

/** From the first row, the last row is "New custom theme…", and Dracula is two above it. */
async function moveToDracula(): Promise<void> {
  await press(END, KEYS.UP, KEYS.UP);
  await session.waitForFrame(/› {3}Dracula/, 5_000);
}

describeFeature(feature, ({ BeforeAllScenarios, AfterAllScenarios, BeforeEachScenario, AfterEachScenario, Scenario }) => {
  BeforeAllScenarios(async () => {
    // No scenario asks the model anything.
    env = await setupRuntime({ runtimeEnvOverrides: { AWS_BEARER_TOKEN_BEDROCK: 'invalid-e2e-token' } });
  });
  AfterAllScenarios(async () => {
    await env.cleanup();
  });
  BeforeEachScenario(async () => {
    home = fs.mkdtempSync(path.join(os.tmpdir(), 'tui-themes-home-'));
    await start();
  });
  AfterEachScenario(async () => {
    await session.stop();
    fs.rmSync(home, { recursive: true, force: true });
  });

  Scenario('Moving through the picker previews a theme and Esc keeps the old one', ({ When, Then, And }) => {
    When('I open the theme picker', openPicker);
    Then('I see the themes beside a sample diff', async () => {
      await session.waitForFrame(/Auto \(match terminal\) · light Light mode · dark Dark mode +Renamed/, 5_000);
      await session.waitForFrame('build failed', 5_000);
    });
    When('I move to "Dracula"', moveToDracula);
    Then('the terminal background becomes "#282a36"', async () => {
      await waitForRaw('\x1b]11;#282a36\x1b\\\x1b]10;#f8f8f2\x1b\\');
    });
    When('I press Esc', async () => {
      await press(KEYS.ESC);
    });
    Then('the terminal gets its own colours back', async () => {
      await waitForRaw(RESET_COLORS);
      await vi.waitFor(() => expect(session.screen()).not.toContain('Renamed'), { timeout: 5_000 });
    });
    And('no setting was written', () => {
      expect(fs.existsSync(settingsPath())).toBe(false);
    });
  });

  Scenario('Enter keeps the chosen theme for the next session', ({ When, And, Then }) => {
    When('I open the theme picker', openPicker);
    And('I move to "Dracula" and press Enter', async () => {
      await moveToDracula();
      await press(KEYS.ENTER);
    });
    Then('settings.json holds the theme "dracula"', async () => {
      await vi.waitFor(() => expect(readJson(settingsPath()).theme).toBe('dracula'), { timeout: 5_000 });
    });
    When('I start Prism again', restart);
    Then('the terminal background becomes "#282a36"', async () => {
      await waitForRaw('\x1b]11;#282a36\x1b\\');
    });
  });

  Scenario('Auto follows the terminal when it turns light', ({ Given, When, Then }) => {
    Given('Auto pairs "solarized-light" with "tokyo-night"', () => {
      fs.mkdirSync(prismDir(), { recursive: true });
      fs.writeFileSync(
        settingsPath(),
        JSON.stringify({ lightTheme: 'solarized-light', darkTheme: 'tokyo-night' }),
      );
    });
    When('I start Prism again', restart);
    // The harness terminal does not name its background, so Auto starts dark.
    Then('the terminal background becomes "#1a1b26"', async () => {
      await waitForRaw('\x1b]11;#1a1b26\x1b\\');
    });
    When('the terminal reports that it turned light', () => {
      session.send('\x1b[?997;2n');
    });
    Then('the terminal background becomes "#fdf6e3"', async () => {
      await waitForRaw('\x1b]11;#fdf6e3\x1b\\');
    });
  });

  Scenario('A theme made in the editor is saved and chosen', ({ When, And, Then }) => {
    When('I open the theme picker', openPicker);
    And('I choose "New custom theme…"', async () => {
      await press(END);
      await session.sendUntilFrame(KEYS.ENTER, 'from base');
    });
    And('I name the theme "Dusk" and set its accent to "#bd93f9"', async () => {
      await press('Dusk', KEYS.DOWN, KEYS.DOWN, '#bd93f9');
      await session.waitForFrame('#bd93f9', 5_000);
    });
    And('I press Enter', async () => {
      await press(KEYS.ENTER);
    });
    Then('the theme file "dusk.json" holds the name "Dusk" and the accent "#bd93f9"', async () => {
      const file = path.join(prismDir(), 'themes', 'dusk.json');
      await vi.waitFor(() => expect(fs.existsSync(file)).toBe(true), { timeout: 5_000 });
      expect(readJson(file)).toEqual({ name: 'Dusk', base: 'dark', overrides: { accent: '#bd93f9' } });
      await session.waitForFrame('Saved ~/.prism/themes/dusk.json.', 5_000);
    });
    And('settings.json holds the theme "custom:dusk"', () => {
      expect(readJson(settingsPath()).theme).toBe('custom:dusk');
    });
  });

  Scenario('A theme file written while the TUI runs shows at once, and a broken one is named', ({ When, Then }) => {
    When('I write the theme file "sunset.json" and a broken "broken.json"', () => {
      const dir = path.join(prismDir(), 'themes');
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, 'sunset.json'), JSON.stringify({ name: 'Sunset', base: 'dracula' }));
      fs.writeFileSync(path.join(dir, 'broken.json'), '{');
    });
    Then('I see "~/.prism/themes/broken.json is not a theme Prism can load"', async () => {
      await session.waitForFrame('~/.prism/themes/broken.json is not a theme Prism can load', 10_000);
    });
    When('I open the theme picker', openPicker);
    Then('I see "Sunset · custom"', async () => {
      await press(END, KEYS.UP);
      await session.waitForFrame('Sunset · custom', 5_000);
    });
  });
});
