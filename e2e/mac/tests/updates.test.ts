import fs from 'node:fs';
import path from 'node:path';
import { expect } from 'vitest';
import { ReleaseServer, forgetCopies, versionOf } from '../release';
import { runFeature } from '../run-feature';

const release = await ReleaseServer.start();
const newer = release.archive('2026.1.2');
let bundle = '';

// The app itself never restarts here: macOS would open it as a normal app, in front of the person.
runFeature('updates', {
  opensApp: false,
  end: () => release.stop(),
  before(world) {
    forgetCopies();
    world.folder = fs.mkdtempSync('/tmp/mac-e2e-updates-');
    bundle = release.copyApp(world.folder, '2026.1.1');
  },
  steps(step, world) {
    const open = () => world.openAgain({ bundle, env: { PRISM_TEST_UPDATES: '1' } });
    step('a newer version is released', async () => {
      release.publish('2026.1.2', newer);
      await open();
    });
    step('a newer version is released, and somebody changed the download', () => {
      release.publish('2026.1.2', newer);
      const changed = Buffer.from(newer);
      changed[changed.length >> 1]! ^= 1;
      release.files.set('/2026.1.2.zip', changed);
    });
    step('no newer version is released', async () => {
      release.publish('2026.1.1', newer);
      await open();
    });
    step('the real download is back', () => release.publish('2026.1.2', newer));
    step('I check for updates', () => world.app.request('command', { id: 'check-for-updates' }) as Promise<void>);
    step('I quit the app', () => world.app.quit());
    step('updates do not download by themselves', () => fs.writeFileSync(path.join(world.folder, 'settings.json'), '{"mac":{"downloadUpdates":false}}'));
    step('I open the app', open);
    step('I open the app again', open);
    step('the app on disk becomes version {string}', (_, version: string) => expect.poll(() => versionOf(bundle), { timeout: 20_000 }).toBe(version));
    step('the app on disk is still version {string}', (_, version: string) => expect(versionOf(bundle)).toBe(version));
  },
});
