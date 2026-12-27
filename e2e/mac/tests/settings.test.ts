import fs from 'node:fs';
import { expect } from 'vitest';
import { runFeature } from '../run-feature';
import type { World } from '../world';

const edit = (world: World, change: Record<string, unknown>) =>
  fs.writeFileSync(world.app.settingsFile, `${JSON.stringify({ ...world.settings(), ...change }, null, 2)}\n`);

runFeature('settings', {
  steps(step, world) {
    step('the settings file holds a setting of the terminal UI', () => edit(world, { showTimestamps: true }));
    step('I open the settings pane {string}', async (_, title: string) => {
      const pane = (await world.app.tree()).windows.flatMap((window) => window.controls).find((item) => item.id.startsWith('pane:') && item.label === title);
      await world.app.request('press', { id: pane!.id });
    });
    step('I choose the appearance {string}', (_, value: string) => world.app.fill('setting:appearance', value));
    step('the file has the appearance {string}', async (_, value: string) => {
      await expect.poll(() => (world.settings().mac as { appearance?: string } | undefined)?.appearance).toBe(value);
    });
    step('the file still has the setting of the terminal UI', () => expect(world.settings().showTimestamps).toBe(true));
    step('the settings file has the dark theme {string} for both clients', (_, slug: string) => edit(world, { darkTheme: slug, mac: { appearance: 'dark' } }));
    step('the theme {string} is chosen', (_, name: string) =>
      world.app.until(`the theme “${name}”`, (tree) => tree.windows.some((window) => window.controls.some((item) => item.id.startsWith('theme:') && item.label === name && item.value === 'selected'))),
    );
    step("the app's dark theme is {string}", async (_, slug: string) => {
      await expect.poll(() => (world.settings().mac as { darkTheme?: string }).darkTheme).toBe(slug);
    });
    step("the terminal UI's dark theme is still {string}", (_, slug: string) => expect(world.settings().darkTheme).toBe(slug));
    step('I edit the file to use another address', async () => {
      await world.app.quit();
      await world.openAgain({ address: undefined, env: {} });
      edit(world, { httpUrl: world.address });
    });
    step('the app is connected to that address', () => world.app.wait({ id: 'connection', value: '' }));
    step('a heartbeat runs', async () => {
      void fetch(`${world.address}/agents/heartbeat/trigger`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' }).catch(() => {});
      await expect.poll(async () => ((await (await fetch(`${world.address}/agents/heartbeat/status`)).json()) as { isRunning: boolean }).isRunning).toBe(true);
    });
    step('I can use {string}', async (_, name: string) => void (await world.app.control(name)));
    step('the last heartbeat is {string}', (_, value: string) => world.app.wait({ id: 'heartbeat-last-run', value }));
    step('the settings file gives {string} the shortcut {string}', async (_, id: string, key: string) => {
      edit(world, { mac: { shortcuts: { [id]: key } } });
      await new Promise((resolve) => setTimeout(resolve, 500));
    });
  },
});
