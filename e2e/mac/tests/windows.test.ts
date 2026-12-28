import { expect } from 'vitest';
import { MacApp, type Tree } from '../app';
import { runFeature } from '../run-feature';

let answer = '';
let shown = '';
let count = 0;
const threads = (tree: Tree) => tree.windows[0]!.controls.filter((item) => item.id.startsWith('thread:'));

runFeature('windows', {
  steps(step, world) {
    step('I open the link to that conversation', async () => {
      const thread = world.read<string>('SELECT threadId FROM conversation_messages ORDER BY createdAt DESC LIMIT 1');
      await world.app.request('open', { url: `prism://conversation/${thread}` });
    });
    step('the app ends without warning and I open it again at once in a new conversation', async () => {
      await world.app.kill();
      world.app = await MacApp.start({ address: world.address, folder: world.folder });
      await world.app.request('command', { id: 'new-conversation' });
    });
    step('I open the search', async () => {
      await world.app.request('command', { id: 'palette' });
      await world.app.wait({ id: 'palette-field' });
    });
    step('the new conversation stays open', async () => {
      await world.app.wait({ id: 'connection', value: '' });
      await new Promise((resolve) => setTimeout(resolve, 1000));
      expect((await world.app.tree()).windows.map((window) => window.rows)).toEqual([[]]);
    });
    step('the sidebar has a new empty conversation, and it is selected', async () => {
      const empty = () => world.read<string>('SELECT id FROM conversation_threads WHERE id NOT IN (SELECT threadId FROM conversation_messages)');
      await world.app.until('an empty conversation, selected', (tree) => {
        const first = threads(tree)[0];
        return tree.windows[0]!.rows.length === 0 && first?.value === 'selected' && first.id === `thread:${empty()}`;
      });
      shown = `thread:${empty()}`;
      count = world.read<number>('SELECT count(*) FROM conversation_threads')!;
    });
    step('I ask for a new conversation and type {string} at once', async (_, text: string) => {
      // Both requests are on the socket before the runtime can answer the first.
      await Promise.all([world.app.request('command', { id: 'new-conversation' }), world.app.request('fill', { id: 'composer', text })]);
    });
    step('the new conversation has {string} in its composer', async (_, text: string) => {
      await world.app.newConversationOpens();
      await new Promise((resolve) => setTimeout(resolve, 300));
      await world.app.wait({ id: 'composer', value: text });
    });
    step('I ask for one more new conversation', async () => {
      await world.app.request('command', { id: 'new-conversation' });
      await new Promise((resolve) => setTimeout(resolve, 500));
    });
    step('the sidebar has the same conversations', async () => {
      expect(threads(await world.app.tree())[0]!.id).toBe(shown);
      expect(world.read<number>('SELECT count(*) FROM conversation_threads')).toBe(count);
    });
    step('both windows show {string}', (_, text: string) =>
      world.app.until(`“${text}” in two windows`, (tree) => tree.windows.filter((window) => window.rows.some((row) => row.text.includes(text))).length === 2),
    );
    step('the app reports a {string}', (_, kind: string) =>
      world.app.until(`a signal “${kind}”`, (tree) => tree.signals.some((signal) => signal.kind === kind)),
    );
    step('another app asks Prism {string}', async (_, text: string) => {
      answer = await world.app.request<string>('ask', { text });
    });
    step('it gets {string}', (_, text: string) => expect(answer).toContain(text));
  },
});
