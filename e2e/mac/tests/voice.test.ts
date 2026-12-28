import fs from 'node:fs';
import path from 'node:path';
import { expect } from 'vitest';
import { FakeComputer } from '../../support/fake-computer';
import { findFreePort } from '../../tui/setup';
import { runFeature } from '../run-feature';

// The stand-in voice service listens when its module loads, on the port that the environment names.
process.env.MOCK_REALTIME_PORT = String(await findFreePort());
await import('../../support/mock-realtime-server');
const { webSuiteRuntimeEnv } = await import('../../support/runtime-command');

let computer: FakeComputer | undefined;

runFeature('voice', {
  runtimeEnv: webSuiteRuntimeEnv(),
  async after(world) {
    if (!computer) return;
    computer.close();
    // Every scenario links a computer of the same name.
    await fetch(`${world.address}/agents/computers/${computer.id}`, { method: 'DELETE' });
    computer = undefined;
  },
  steps(step, world) {
    step('the caption shows {string}', (_, text: string) =>
      world.app.until(`a caption “${text}”`, (tree) => tree.windows.some((window) => window.controls.some((item) => item.id.startsWith('caption:') && item.value === text) || window.rows.some((row) => row.text === text))),
    );
    step('the call is over', () => world.app.wait({ id: 'call', gone: true }));
    step('I speak for a second', async () => {
      await world.app.wait({ id: 'dictation', value: 'recording' });
      await new Promise((resolve) => setTimeout(resolve, 1500));
    });
    step('the composer has the dictated words', () =>
      world.app.until('dictated words', (tree) => tree.windows.some((window) => window.controls.some((item) => item.id === 'composer' && item.value?.includes('Mock dictation')))),
    );
    step('the computer {string} is linked', async (_, name: string) => {
      const jpeg = fs.readFileSync(path.resolve(import.meta.dirname, '../screen.jpg'));
      computer = await FakeComputer.connect(name, { jpeg, width: 1280, height: 800 }, world.address);
    });
    step('the conversation shows that the agent uses {string}', (_, name: string) =>
      world.app.until(`the agent uses ${name}`, (tree) => tree.windows.some((window) => window.controls.some((item) => item.id === 'computer-bar' && item.label.endsWith(`is using ${name}`)))),
    );
    step('I press that computer', () => world.app.press('computer-bar'));
    step('the agent is idle', () => world.app.wait({ id: 'connection', value: '' }));
    step('the computer is beside the conversation', () =>
      world.app.until('the computer beside the conversation', (tree) => tree.windows.some((window) => window.controls.some((item) => item.id === 'computer-close' && !item.outOfView) && window.controls.some((item) => item.id === 'composer'))),
    );
    step('the agent is stopped until I return control', () => world.app.wait({ id: 'computer-status', value: 'You have control. Prism is stopped until you press Esc.' }));
    step('the computer gets the key {string}', (_, key: string) =>
      expect.poll(() => JSON.stringify(computer!.received.filter((item) => item.method.startsWith('input.')))).toContain(`"${key}"`),
    );
  },
});
