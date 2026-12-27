import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { afterAll, beforeAll, expect, test } from 'vitest';
import { MAC_APP } from '../app';
import { World } from '../world';

/** A shared CI machine is slower than a person's Mac. `PRISM_SPEED_FACTOR` loosens the limits of time for it. */
const FACTOR = Number(process.env.PRISM_SPEED_FACTOR || 1);
const MB = 1024 * 1024;
const world = new World();
interface Stats { memory: number; launch: number; cpu: number }

beforeAll(async () => {
  await world.start();
  await world.open();
  await world.app.send('write a lot');
  await world.app.wait({ text: 'Paragraph 60 of a long reply.' });
  // The copy of the conversation is on disk, so the next launch shows it at once.
  await world.app.quit();
});
afterAll(async () => {
  await world.close();
  await world.stop();
});

test('opens in 250 ms, with the last conversation', async () => {
  const launches: number[] = [];
  for (let run = 0; run < 7; run += 1) {
    await world.openAgain();
    launches.push((await world.app.request<Stats>('stats')).launch);
    expect((await world.app.tree()).windows[0]!.rows.length).toBeGreaterThan(1);
    await world.app.quit();
  }
  const middle = [...launches].sort((a, b) => a - b)[3]!;
  console.log(`launch: ${launches.map(Math.round).join(', ')} ms, middle ${Math.round(middle)} ms`);
  expect(middle).toBeLessThan(250 * FACTOR);
});

test('uses less than 200 MB and almost no processor time while it waits', async () => {
  await world.openAgain();
  await new Promise((resolve) => setTimeout(resolve, 5000));
  const before = await world.app.request<Stats>('stats');
  await new Promise((resolve) => setTimeout(resolve, 20_000));
  const after = await world.app.request<Stats>('stats');
  const idle = ((after.cpu - before.cpu) / 20) * 100;
  console.log(`memory: ${Math.round(after.memory / MB)} MB, idle: ${idle.toFixed(3)} %`);
  expect(after.memory).toBeLessThan(200 * MB);
  expect(idle).toBeLessThan(0.1 * FACTOR);
});

test('stays the same size after many turns', async () => {
  const turn = async (count: number) => {
    for (let run = 0; run < count; run += 1) {
      await world.app.request('command', { id: 'new-conversation' });
      await world.app.newConversationOpens();
      await world.app.send('write a lot');
      await world.app.wait({ text: 'Paragraph 60 of a long reply.' });
    }
    return (await world.app.request<Stats>('stats')).memory;
  };
  const early = await turn(15);
  const late = await turn(60);
  console.log(`memory after 15 turns: ${Math.round(early / MB)} MB, after 75: ${Math.round(late / MB)} MB`);
  expect(late - early).toBeLessThan(25 * MB);
});

test('downloads in 15 MB', () => {
  const zip = path.join(world.folder, 'app.zip');
  execFileSync('/usr/bin/ditto', ['-c', '-k', '--keepParent', '--norsrc', MAC_APP, zip]);
  expect(fs.statSync(zip).size).toBeLessThan(15 * MB);
});
