/**
 * Step definitions for the agent's computer and the user's own screen in a call (web).
 *
 * The chat is driven as a user drives it, in a real browser against a real runtime: the
 * call bar shares and records, Chromium's synthetic capture device is the voice, and
 * `support/mock-realtime-server.ts` stands in for OpenAI's Realtime API. The agent's own
 * desktop is a real one, which a share opens to receive the pictures.
 */

import { createBdd } from 'playwright-bdd';
import { expect, test, type Page } from '@playwright/test';
import { HomePage } from '../pages/home.page';
import {
  EXCHANGE_TIMEOUT_MS,
  callToolNext,
  describeBrowser,
  describeExchange,
  getBaseline,
  readState,
  waitForModel,
} from '../support/voice-model';

const { Given, When, Then } = createBdd();

/** The window the model must hear nothing in while a recording runs. */
const QUIET_WINDOW_MS = 2_000;

const callBar = (page: Page) => page.getByTestId('voice-call-bar');
const shareButton = (page: Page) =>
  page.getByRole('button', { name: /^(Share|Stop sharing) your screen$/ });
const recordButton = (page: Page) =>
  page.getByRole('button', { name: /^(Record|Stop recording) your screen$/ });

/** How long a recording runs for: enough narration to hand over, and more than one look. */
const RECORDING_MS = 4_000;

/** What the call bar says, and what the browser complained about. */
const describeCall = (page: Page) => async (): Promise<string> => {
  const bar = (await callBar(page).count()) > 0 ? ((await callBar(page).textContent()) ?? '').trim() : null;
  const alert = (await page.getByRole('alert').count()) > 0
    ? ((await page.getByRole('alert').first().textContent()) ?? '').trim()
    : null;
  const label = async (locator: ReturnType<typeof shareButton>) =>
    (await locator.count()) > 0 ? await locator.first().getAttribute('aria-label') : null;
  // Both say what they would do next, so they report the state they are in. The share
  // matters to a recording failure: a picker the browser refuses leaves no message.
  return (
    `call bar=${bar === null ? 'absent' : JSON.stringify(bar)}, ` +
    `refusal=${alert === null ? 'none' : JSON.stringify(alert)}, ` +
    `share=${(await label(shareButton(page))) ?? 'absent'}, ` +
    `record=${(await label(recordButton(page))) ?? 'absent'}. ${describeBrowser()}`
  );
};

Given('the runtime can give the agent a computer', async ({ page }) => {
  const response = await fetch('http://localhost:3003/agents/me');
  const { hasComputer } = (await response.json()) as { hasComputer?: boolean };
  if (hasComputer) {
    await returnAbandonedControl(page);
    return;
  }
  // These scenarios need a desktop, so there is nothing to assert without one. CI
  // installs the toolchain, so a missing computer there is a broken job rather than a
  // host that was never going to have one — and a scenario that quietly stops running
  // is worse than one that fails.
  if (process.env.CI) {
    throw new Error(
      'the runtime reports no computer: the desktop toolchain is missing on this runner',
    );
  }
  test.skip(true, 'this host has no desktop toolchain, so the agent has no computer');
});

/**
 * Hand the desktop back where a scenario ended while it held control.
 *
 * Closing the viewer keeps the desktop paused for that viewer's return, which is what a
 * person wants and what the next scenario cannot work around: its own computer work would
 * wait for a hand-back nobody is left to give.
 */
async function returnAbandonedControl(page: Page): Promise<void> {
  const paused = async () =>
    (await (await fetch('http://localhost:3003/agents/computers/local')).json()).paused === true;
  if (!(await paused())) return;
  await page.goto('/chat?computer=local');
  const panel = page.getByLabel('Computer panel', { exact: true });
  await panel.getByLabel("The agent's screen").waitFor({ timeout: 60_000 });
  await panel.getByRole('button', { name: 'Return control', exact: true }).click();
  await expect.poll(paused, { timeout: 30_000 }).toBe(false);
}

/**
 * A screen for the chat to share, since this runner has none.
 *
 * `--auto-select-desktop-capture-source` answers the browser's picker by naming a screen,
 * and measured on a machine with no `DISPLAY` there is no screen to name: the picker waits
 * for a person and the share never starts. The suite hands Chromium a synthetic microphone
 * for the same reason, and this is the same substitution for the other half of a
 * recording. What it does not cover is the picker itself, which is the browser's.
 */
async function stubDisplayCapture(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const canvas = document.createElement('canvas');
    canvas.width = 1280;
    canvas.height = 720;
    const ctx = canvas.getContext('2d');
    let step = 0;
    // Redrawn so the screen changes, which is what the page keeps a picture of.
    const draw = () => {
      step += 1;
      if (!ctx) return;
      ctx.fillStyle = `hsl(${(step * 40) % 360} 60% 28%)`;
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.fillStyle = 'white';
      ctx.font = '88px sans-serif';
      ctx.fillText(`step ${step}`, 90, 380);
    };
    draw();
    setInterval(draw, 1_000);
    navigator.mediaDevices.getDisplayMedia = async () => canvas.captureStream(10);
  });
}

Given('I open a fresh chat with a screen of mine to share', async ({ page }) => {
  // The share opens the agent's desktop, and a cold one takes most of the default budget.
  test.setTimeout(300_000);
  await stubDisplayCapture(page);
  await new HomePage(page).navigate();
});

When('I share my screen in the call', async ({ page }) => {
  // The picker is answered by `stubDisplayCapture`, installed when the chat opened.
  await shareButton(page).click();
  try {
    await expect(shareButton(page)).toHaveAttribute('aria-label', 'Stop sharing your screen', {
      timeout: EXCHANGE_TIMEOUT_MS,
    });
  } catch {
    throw new Error(`the share did not start. ${await describeCall(page)()}`);
  }
  await expect(callBar(page)).toContainText('You\'re sharing your screen');
});

When('I stop sharing my screen', async ({ page }) => {
  await shareButton(page).click();
  await expect(shareButton(page)).toHaveAttribute('aria-label', 'Share your screen');
  await expect(callBar(page)).not.toContainText('You\'re sharing your screen');
});

Then('the call hears that I started sharing my screen', async () => {
  await expect
    .poll(async () => (await readState()).contextText, { timeout: 120_000 })
    .toContain('Your user has just started sharing their screen with you.');
});

Then('the call hears that I stopped sharing my screen', async () => {
  await expect
    .poll(async () => (await readState()).contextText, { timeout: 30_000 })
    .toContain('Your user has stopped sharing their screen.');
});

// The call hears that a share started once a picture of it is kept, so it follows that step.
Given("the voice model's next answer looks at my screen", async () => {
  await callToolNext('computer_user_screen');
});

Then('the voice model got a picture of my screen back', async () => {
  await expect
    .poll(
      async () => (await readState()).toolOutputs.filter((result) => result.name === 'computer_user_screen').length,
      { timeout: 60_000 },
    )
    .toBeGreaterThan(0);
  const result = (await readState()).toolOutputs.find((item) => item.name === 'computer_user_screen');
  expect(result!.output).toContain("This is your user's shared screen");
});

When('I record my screen for a few seconds', async ({ page }) => {
  await recordButton(page).click();
  try {
    await expect(recordButton(page)).toHaveAttribute('aria-label', 'Stop recording your screen', {
      timeout: EXCHANGE_TIMEOUT_MS,
    });
  } catch {
    throw new Error(`the recording did not start. ${await describeCall(page)()}`);
  }
  // Long enough for the microphone to carry something worth handing over, and for the
  // sampler to have looked at the screen more than once.
  await new Promise((resolve) => setTimeout(resolve, RECORDING_MS));
});

Then('the voice model hears nothing while the recording runs', async ({ page }) => {
  // The narration goes into the recording instead of the session. Silence here is the
  // whole point: the agent does not answer over a demonstration.
  const settled = await readState();
  await new Promise((resolve) => setTimeout(resolve, QUIET_WINDOW_MS));
  const after = await readState();
  expect(
    Math.round(after.inboundMs - settled.inboundMs),
    `the recording's narration still reached the voice model live. ` +
      `${describeExchange(after)}. ${await describeCall(page)()}`,
  ).toBe(0);
});

When('I stop the recording', async ({ page }) => {
  await recordButton(page).click();
  await expect(recordButton(page)).toHaveAttribute('aria-label', 'Record your screen');
});

Then('the voice model is given my screen and my voice from the recording', async ({ page }) => {
  await waitForModel(
    'the recording reaching the voice model as pictures and narration',
    (state) =>
      state.recordingSegments - getBaseline().recordingSegments > 0 &&
      state.recordingImages - getBaseline().recordingImages > 0 &&
      state.recordingAudioMs - getBaseline().recordingAudioMs > 0,
    describeCall(page),
  );
});
