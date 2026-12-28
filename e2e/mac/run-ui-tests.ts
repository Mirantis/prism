/**
 * Runs the app's XCUITests against a real runtime with the scripted model.
 *
 * These tests open visible windows and use the keyboard and the pointer, so they run on a CI machine or in a virtual
 * machine. `PRISM_ALLOW_UI_TESTS=1` says that this is one.
 */

import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { World } from './world';

const MAC = path.resolve(import.meta.dirname, '../../mac');

if (process.env.GITHUB_ACTIONS !== 'true' && process.env.PRISM_ALLOW_UI_TESTS !== '1') {
  console.error('These tests take the keyboard and the pointer. Run them in a virtual machine, with PRISM_ALLOW_UI_TESTS=1.');
  process.exit(1);
}

/** `xcodebuild -quiet` names the tests that failed and leaves out why. The result has the reasons. */
function sayFailures(result: string): void {
  try {
    const summary = JSON.parse(execFileSync('xcrun', ['xcresulttool', 'get', 'test-results', 'summary', '--path', result], { encoding: 'utf8' })) as {
      testFailures?: Array<{ testName: string; failureText: string }>;
    };
    for (const failure of summary.testFailures ?? []) console.error(`${failure.testName}: ${failure.failureText}`);
  } catch (error) {
    console.error(`The reasons could not be read: ${String(error)}`);
  }
}

async function main(): Promise<void> {
  const world = new World();
  await world.start();
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'mac-ui-'));
  // The app is not in Applications here, and its question about that would cover the window.
  const settings = { sounds: false, quickAskShortcut: 'ctrl+opt+space', staysOutOfApplications: true };
  fs.writeFileSync(path.join(folder, 'settings.json'), JSON.stringify({ mac: settings }));
  const result = path.join(MAC, '.build/ui-tests.xcresult');
  fs.rmSync(result, { recursive: true, force: true });
  // A test runner in Xcode cannot tell the model to answer, so a held answer goes after a few seconds.
  const releases = setInterval(() => world.model.release(), 6000);
  try {
    // xcodebuild runs in a process of its own, so this one keeps serving the model.
    const status = await new Promise<number | null>((resolve) => {
      const child = spawn(
        'xcodebuild',
        ['test', '-project', 'Prism.xcodeproj', '-scheme', 'Prism', '-destination', 'platform=macOS,arch=arm64', '-derivedDataPath', '.build/xcode-ui', '-resultBundlePath', result, '-quiet'],
        // xcodebuild gives a variable with this prefix to the tests, without the prefix.
        { cwd: MAC, stdio: 'inherit', env: { ...process.env, TEST_RUNNER_PRISM_HTTP_URL: world.address, TEST_RUNNER_PRISM_TEST_FOLDER: folder } },
      );
      child.on('exit', resolve);
    });
    process.exitCode = status ?? 1;
    if (status !== 0) sayFailures(result);
  } finally {
    clearInterval(releases);
    await world.stop();
    fs.rmSync(folder, { recursive: true, force: true });
  }
}

void main();
