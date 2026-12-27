import path from 'node:path';
import { expect } from 'vitest';
import { runFeature } from '../run-feature';
import type { World } from '../world';

const EXAMPLES = path.resolve(import.meta.dirname, '../../../extensions/target/wasm32-wasip2/release');

const openPane = async (world: World, id: string) => {
  await world.app.request('command', { id: 'settings' });
  await world.app.wait({ id: `pane:${id}` });
  await world.app.request('press', { id: `pane:${id}` });
};

runFeature('pages', {
  steps(step, world) {
    step('the runtime has the task {string}', (_, name: string) =>
      expect.poll(() => world.read<string>('SELECT name FROM cron_tasks WHERE name = ?', name)).toBe(name),
    );
    step('I open the document {string} in Settings', async (_, field: string) => {
      await openPane(world, 'profile');
      await world.app.press(`document:${field}`);
      await world.app.wait({ id: 'document-text' });
    });
    const document = (field: string) => world.read<string>(`SELECT ${field} FROM agent_workspaces`);
    step("the runtime's document {string} is {string}", (_, field: string, text: string) => expect.poll(() => document(field)).toBe(text));
    step("the runtime's document {string} is not {string}", (_, field: string, text: string) => expect.poll(() => document(field)).not.toBe(text));
    step('the version {string} is compared with the one before it', async (_, title: string) => {
      await world.app.wait({ text: title });
      await world.app.wait({ id: 'compare-with' });
      const picker = (await world.app.tree()).windows.flatMap((window) => window.controls).find((item) => item.id === 'compare-with')!;
      expect(picker.value).not.toBe('Current text');
    });
    step('I restore the version before {string}', async (_, title: string) => {
      const versions = (await world.app.tree()).windows.flatMap((window) => window.controls).filter((item) => item.id.startsWith('revision:'));
      expect(versions[0]!.label).toBe(title);
      await world.app.request('press', { id: versions[1]!.id });
      await world.app.wait({ id: 'compare-with', value: 'Current text' });
      await world.app.press('restore-version');
    });
    step('the task {string} gets the steps {string} and {string}', async (_, name: string, first: string, second: string) => {
      const id = () => world.read<string>('SELECT id FROM cron_tasks WHERE name = ?', name);
      await expect.poll(id).toBeTruthy();
      world.write('UPDATE cron_tasks SET workflow = ? WHERE id = ?', JSON.stringify({
        start: 'a',
        steps: [
          { id: 'a', name: first, kind: 'code', code: 'return [];', next: ['b'] },
          { id: 'b', name: second, kind: 'agent', prompt: 'Write them.', next: [] },
        ],
      }), id());
    });
    step('I open the steps of {string}', async (_, name: string) => {
      await world.app.request('command', { id: 'new-conversation' });
      await world.app.request('press', { id: 'page:tasks' });
      await world.app.wait({ id: `workflow:${name}` });
      await world.app.request('press', { id: `workflow:${name}` });
    });
    step('the steps {string} and {string} are in view', (_, first: string, second: string) =>
      world.app.until('both steps in view', (tree) => {
        const shown = tree.windows.flatMap((window) => window.controls).filter((item) => item.id.startsWith('step:') && !item.outOfView);
        return [first, second].every((name) => shown.some((item) => item.label === name));
      }),
    );
    step('the step {string} has the details {string}', (_, name: string, text: string) =>
      world.app.until(`the details of “${name}”`, (tree) => tree.windows.some((window) => window.controls.some((item) => item.id === 'step-detail' && item.label === name && item.value === text))),
    );
    step('every model call was three days ago', () => world.write('UPDATE llm_calls SET createdAt = createdAt - 3 * 24 * 3600 * 1000'));
    step('the page shows no model calls', () => world.app.wait({ id: 'stat:Model calls', value: '0' }));
    step('I choose the time {string}', (_, time: string) => world.app.fill('usage-time', time));
    step('the page shows every model call', async () => {
      const count = world.read<number>('SELECT count(*) FROM llm_calls')!;
      expect(count).toBeGreaterThan(0);
      await world.app.wait({ id: 'stat:Model calls', value: String(count) });
    });
    step('the editor shows the check', () => world.app.wait({ id: 'event-check' }));
    step('the editor says what is wrong with the interval', () => world.app.wait({ id: 'problem:checkIntervalMinutes' }));
    step('I set the interval to {string}', (_, text: string) => world.app.fill('task-checkIntervalMinutes', text));
    step('I save the task again', () => world.app.press('Save'));
    step('the task {string} checks every {int} minutes', (_, name: string, minutes: number) =>
      expect.poll(() => world.read<number>('SELECT checkIntervalMinutes FROM cron_tasks WHERE name = ?', name)).toBe(minutes),
    );
    step('I press the switch {string}', (_, name: string) => world.app.press(`task-active:${name}`));
    step('the task {string} is off', (_, name: string) => world.app.wait({ id: `task-active:${name}`, value: 'off' }));
    step("I can't press {string}", async (_, name: string) => {
      const tree = await world.app.tree();
      expect(tree.windows.flatMap((window) => window.controls).find((item) => item.label === name)?.disabled).toBe(true);
    });
    step('the editor says what is wrong with the name', () => world.app.wait({ id: 'problem:name' }));
    step("I fill the webhook's name with {string}", (_, name: string) => world.app.fill('webhook-name', name));
    step('I create the webhook again', () => world.app.press('Create'));
    step('the runtime has the webhook {string} with the header {string}', (_, name: string, header: string) =>
      expect.poll(() => world.read<string>('SELECT authHeader FROM webhook_subscriptions WHERE name = ?', name)).toBe(header),
    );
    step('the Slack channel {string} is linked', (_, name: string) => {
      world.linkSlackChannel(name.slice(1));
    });
    step('I send its messages to {string}', (_, place: string) => world.app.fill('task-delivery', place));
    step('the task {string} posts to the channel {string}', (_, task: string, channel: string) =>
      expect.poll(() => world.read<string>('SELECT channelIds FROM cron_tasks WHERE name = ?', task)).toContain(world.linkSlackChannel(channel.slice(1))),
    );
    step('I open the only conversation that cost something', async () => {
      const isRow = (id: string) => id.startsWith('spending-thread:');
      await world.app.until('one conversation with a cost', (tree) => tree.windows.some((window) => window.controls.filter((item) => isRow(item.id)).length === 1));
      const row = (await world.app.tree()).windows.flatMap((window) => window.controls).find((item) => isRow(item.id))!;
      await world.app.request('press', { id: row.id });
    });
    step('I open its only request', async () => {
      const isRow = (id: string) => id.startsWith('spending-request:');
      await world.app.until('one request', (tree) => tree.windows.some((window) => window.controls.filter((item) => isRow(item.id)).length === 1));
      const row = (await world.app.tree()).windows.flatMap((window) => window.controls).find((item) => isRow(item.id))!;
      await world.app.request('press', { id: row.id });
    });
    step('I press the switch of the webhook {string}', (_, name: string) => world.app.press(`webhook-active:${name}`));
    step('the webhook {string} is off', (_, name: string) => world.app.wait({ id: `webhook-active:${name}`, value: 'off' }));
    step('I open the part {string}', (_, name: string) => world.app.fill('activity-part', name));
    // An install turns the extension on.
    step('I install the extension {string}', async (_, file: string) => {
      await openPane(world, 'extensions');
      await world.app.wait({ id: 'extension-file' });
      await world.app.request('fill', { id: 'extension-file', text: path.join(EXAMPLES, `${file}.wasm`) });
      await world.app.wait({ id: `extension:${file.replaceAll('_', '-')}`, value: 'on' });
      await world.app.request('close', { title: 'Extensions' });
    });
    step('I turn the extension {string} off and on', async (_, extension: string) => {
      const id = `extension:${extension}`;
      await openPane(world, 'extensions');
      await world.app.wait({ id, value: 'on' });
      await world.app.request('press', { id });
      await world.app.wait({ id, value: 'off' });
      await world.app.request('press', { id });
      await world.app.press('allow-extension');
      await world.app.wait({ id, value: 'on' });
      await world.app.request('close', { title: 'Extensions' });
    });
    step('the page shows rows', () => world.app.until('rows on the page', (tree) => tree.windows.some((window) => window.title === 'Live clock' && window.rows.length > 0)));
  },
});
