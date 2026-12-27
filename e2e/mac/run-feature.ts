/** Runs a feature file with the steps that every feature of the Mac suite shares, and the steps of its own. */

import fs from 'node:fs';
import path from 'node:path';
import { describeFeature, loadFeatureFromText } from '@amiceli/vitest-cucumber';
import { expect } from 'vitest';
import { World } from './world';

type StepBody = (context: unknown, ...values: never[]) => Promise<void> | void;
type DefineStep = (text: string, body: StepBody) => void;

export interface FeatureOptions {
  world?: World;
  runtimeEnv?: Record<string, string>;
  /** False for a feature that opens the app itself. */
  opensApp?: boolean;
  /** False for a feature that needs no runtime. */
  startsRuntime?: boolean;
  steps?: (step: DefineStep, world: World) => void;
  before?: (world: World) => Promise<void> | void;
  after?: (world: World) => Promise<void> | void;
  /** Runs once, after the last scenario. */
  end?: () => void;
}

export function runFeature(name: string, options: FeatureOptions = {}): void {
  const feature = loadFeatureFromText(fs.readFileSync(path.join(import.meta.dirname, 'features', `${name}.feature`), 'utf8'));
  const world = options.world ?? new World();
  describeFeature(feature, ({ BeforeAllScenarios, AfterAllScenarios, BeforeEachScenario, AfterEachScenario, Scenario, defineSteps }) => {
    BeforeAllScenarios(async () => {
      if (options.startsRuntime !== false) await world.start(options.runtimeEnv);
    });
    AfterAllScenarios(async () => {
      await world.stop();
      options.end?.();
    });
    BeforeEachScenario(async () => {
      await options.before?.(world);
      if (options.opensApp !== false) await world.open();
    });
    AfterEachScenario(async () => {
      await world.close();
      await options.after?.(world);
    });
    defineSteps(({ Step }) => {
      const step = Step as unknown as DefineStep;
      sharedSteps(step, world);
      options.steps?.(step, world);
    });
    // A failed step ends its scenario, so the first failure is the one to read.
    for (const scenario of feature.scenarii) Scenario(scenario.description, () => {});
  });
}

function sharedSteps(step: DefineStep, world: World): void {
  step('I send {string}', (_, text: string) => world.app.send(text));
  step('I write {string}', (_, text: string) => world.app.fill('composer', text));
  step('I press {string}', (_, name: string) => world.app.press(name));
  step('I fill {string} with {string}', (_, name: string, text: string) => world.app.fill(name, text));
  step('I type the key {string}', (_, key: string) => world.app.request('key', { key }) as Promise<void>);
  step('I choose {string} in the menu', async (_, title: string) => {
    await world.app.request('command', { id: title });
    if (title === 'New Conversation') await world.app.newConversationOpens();
  });
  step('I open the link {string}', (_, url: string) => world.app.request('open', { url }) as Promise<void>);
  step('I see {string}', (_, text: string) => world.app.wait({ text }));
  step('I do not see {string}', (_, text: string) => world.app.wait({ text, gone: true }));
  step('the agent says {string}', (_, text: string) =>
    world.app.until(`the agent says “${text}”`, (tree) => tree.windows.some((window) => window.rows.some((row) => row.speaker !== 'You' && row.text.includes(text)))),
  );
  step('the composer holds {string}', (_, text: string) => world.app.wait({ id: 'composer', value: text }));
  step('the window is called {string}', (_, title: string) => world.app.until(`a window “${title}”`, (tree) => tree.windows.some((window) => window.title === title)));
  step('there are {int} windows', (_, count: number) => world.app.until(`${count} windows`, (tree) => tree.windows.length === count));
  step('the model answers', async () => {
    await expect.poll(() => world.model.isHolding, { timeout: 15_000 }).toBe(true);
    world.model.release();
  });
  step('I quit the app and open it again', async () => {
    await world.app.quit();
    await world.openAgain();
  });
  step('the app ends without warning and I open it again', async () => {
    await world.app.kill();
    await world.openAgain();
  });
  step('Prism is not the app in front', async () => {
    expect((await world.app.tree()).active).toBe(false);
  });
}
