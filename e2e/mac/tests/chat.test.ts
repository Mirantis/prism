import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { expect } from 'vitest';
import type { Tree } from '../app';
import { runFeature } from '../run-feature';

runFeature('chat', {
  steps(step, world) {
    step('the composer is empty', () => world.app.wait({ id: 'composer', value: '' }));
    step('my message {string} shows', (_, text: string) =>
      world.app.until(`my message “${text}”`, (tree) => tree.windows.some((window) => window.rows.some((row) => row.speaker === 'You' && row.text.includes(text)))),
    );
    step('I open the tool call', async () => {
      const call = (tree: Tree) => tree.windows.flatMap((window) => window.rows).flatMap((row) => row.actions).find((action) => action.id.startsWith('fold:call:'));
      await world.app.until('a tool call', (tree) => call(tree) !== undefined);
      await world.app.request('press', { id: call(await world.app.tree())!.id });
    });
    step('I copy the table', () => world.app.request('copy-table') as Promise<void>);
    step("the clipboard holds the table's rows, with a tab between cells", async () => {
      expect(await world.app.request('clipboard')).toBe('Service\tDeploys\napi\t14\nweb\t9');
    });
    step('I save the chart as a picture', () => world.app.fill('save-chart:Deploys per day', path.join(world.folder, 'chart.png')));
    step('the picture is a PNG file', () => {
      expect(fs.readFileSync(path.join(world.folder, 'chart.png')).subarray(1, 4).toString()).toBe('PNG');
    });
    step('both windows show who pressed it', () =>
      world.app.until('the press in both windows', (tree) => tree.windows.filter((window) => window.controls.some((item) => item.label === 'Skip' && item.disabled)).length === 2),
    );
    step('I drop the file {string} on the composer', async (_, name: string) => {
      const file = path.join(world.folder, name);
      fs.writeFileSync(file, 'Some notes');
      await world.app.request('drop', { path: file });
      await world.app.wait({ text: name });
    });
    step('the runtime has the file {string}', (_, name: string) => {
      expect(world.read<string>('SELECT filename FROM message_attachments WHERE messageId IS NOT NULL AND filename = ?', name)).toBe(name);
    });
    step('the window shows the context usage', () => world.app.wait({ id: 'context-done' }));
    step('a conversation in a folder with uncommitted changes', async () => {
      const folder = path.join(world.folder, 'work');
      fs.mkdirSync(folder);
      const git = (...args: string[]) => execFileSync('git', ['-c', 'user.name=Ada', '-c', 'user.email=ada@example.com', '-c', 'commit.gpgsign=false', ...args], { cwd: folder });
      fs.writeFileSync(path.join(folder, 'notes.txt'), 'One\nTwo\n');
      git('init', '-q');
      git('add', '.');
      git('commit', '-q', '-m', 'Start');
      fs.writeFileSync(path.join(folder, 'notes.txt'), 'One\nThree\n');
      fs.writeFileSync(path.join(folder, 'todo.txt'), 'Call Ada\n');
      fs.writeFileSync(world.app.settingsFile, JSON.stringify({ mac: { defaultFolder: folder } }));
      await world.app.request('command', { id: 'settings' });
      await world.app.wait({ id: 'setting:defaultFolder', value: folder });
      await world.app.request('close', { title: 'General' });
      await world.app.request('command', { id: 'new-conversation' });
      // A conversation without a title has the name of its folder.
      await world.app.until("the folder's conversation", (tree) => tree.windows[0]!.title === 'work');
    });
    step('the window shows that {string} has {int} added and {int} removed line', (_, name: string, added: number, removed: number) =>
      world.app.until('the changed file', (tree) =>
        tree.windows.some((window) => window.controls.some((item) => item.id === `change:${name}` && item.label === `${name}, ${added} added, ${removed} removed`)),
      ),
    );
    step('the window shows the new file {string}', (_, name: string) =>
      world.app.until('the new file', (tree) => tree.windows.some((window) => window.controls.some((item) => item.label.startsWith(`${name}, new file`)))),
    );
    // The app saves a draft 300 ms after the last key.
    step('the draft is saved', () => new Promise<void>((resolve) => setTimeout(resolve, 700)));
    step('the runtime restarts', async () => {
      await world.runtime.restart();
      await world.app.wait({ id: 'connection', value: '' }, 30);
    });
  },
});
