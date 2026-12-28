import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { expect } from 'vitest';
import { ReleaseServer, versionOf } from '../release';
import { runFeature } from '../run-feature';

const SCRIPT = path.resolve(import.meta.dirname, '../../../install-mac.sh');
const release = await ReleaseServer.start();
const archives = { 'v2026.1.1': release.archive('2026.1.1'), 'v2026.1.2': release.archive('2026.1.2') };
type Tag = keyof typeof archives;
let tag: Tag = 'v2026.1.1';
let output = '';

runFeature('install', {
  opensApp: false,
  end: () => release.stop(),
  before(world) {
    world.folder = fs.mkdtempSync('/tmp/mac-e2e-install-');
  },
  steps(step, world) {
    const folder = () => path.join(world.folder, 'Applications');
    step('the release {string} is out', (_, next: Tag) => {
      tag = next;
      release.publishForInstaller(tag, archives[tag]);
    });
    step('the release {string} is out with a damaged download', (_, next: Tag) => {
      tag = next;
      release.publishForInstaller(tag, archives[tag]);
      release.files.set(`/prism-${tag}-mac-app.zip`, archives[tag].subarray(0, 100_000));
    });
    const install = async () => {
      output = '';
      // Read from stdin, as `curl … | bash` runs it.
      const child = spawn('/bin/bash', { env: { ...process.env, PRISM_VERSION: tag, PRISM_APP_FOLDER: folder(), PRISM_DOWNLOAD_BASE: release.url, PRISM_NO_OPEN: '1' } });
      for (const stream of [child.stdout, child.stderr]) stream.on('data', (data: Buffer) => (output += data.toString()));
      child.stdin.end(fs.readFileSync(SCRIPT));
      await new Promise((resolve) => child.once('close', resolve));
    };
    const open = () => world.openAgain({ bundle: path.join(folder(), 'Prism.app') });
    step('I run the install command', install);
    step('the app is installed and open', async () => {
      await install();
      await open();
    });
    step('it says {string}', (_, text: string) => expect(output).toContain(text));
    step('I open the installed app', open);
    step('the app has quit', () => expect(world.app.process.exitCode).toBe(0));
    step('the form still has the name {string}', (_, name: string) => world.app.wait({ id: 'task-name', value: name }));
    step('the installed app has the version {string}', (_, version: string) => {
      expect(versionOf(path.join(folder(), 'Prism.app'))).toBe(version);
      expect(fs.readdirSync(folder())).toEqual(['Prism.app']);
    });
  },
});
