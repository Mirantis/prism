import { randomUUID } from 'node:crypto';
import WebSocket from 'ws';
import { createBdd } from 'playwright-bdd';
import { expect, test, type Page } from '@playwright/test';
import { HomePage } from '../pages/home.page';
import { SIGN_IN_PASSWORD, startComputerSite } from '../support/computer-site';
import * as dbHelper from '../support/db-helper';
import { getSlackState } from '../support/slack-state';
import { callToolNext, readState, releaseAnswer } from '../support/voice-model';
import { DEFAULT_AGENT_ID } from '../fixtures/test-data';

const { Given, When, Then, After } = createBdd();
let site: Awaited<ReturnType<typeof startComputerSite>> | undefined;
/** A goal the scenario started, which keeps its loop until it is stopped. */
let goalId: string | undefined;

After(async ({ context }) => {
  await site?.close();
  site = undefined;
  if (goalId) await context.request.delete(`/agents/goals/${goalId}`);
  goalId = undefined;
  // Control survives closing a viewer, and every later turn waits on the computer, so a
  // scenario that fails while holding control or leaving work queued would stall the next one.
  const status = async () => (await context.request.get('/agents/computers/local')).json();
  // A background run waits for the answer to its help request, so close every open request.
  for (const help of (await status()).help as Array<{ id: string; status: string }>) {
    if (help.status !== 'waiting') continue;
    await context.request.post(`/agents/computer/help/${help.id}`, { data: { action: 'dismiss' } });
  }
  if ((await status()).paused) {
    for (const open of context.pages()) await open.close();
    const viewer = await context.newPage();
    await viewer.goto('/chat?computer=local');
    await viewer
      .getByLabel('Computer panel', { exact: true })
      .getByRole('button', { name: 'Return control', exact: true })
      .click();
    await expect.poll(async () => (await status()).paused).toBe(false);
    await viewer.close();
  }
  await expect
    .poll(
      async () => {
        const now = await status();
        if (now.owner) await context.request.post('/agents/computers/local/stop');
        return Boolean(now.owner) || now.waiting.length > 0 || now.awaitingHelp.length > 0;
      },
      { timeout: 60_000 },
    )
    .toBe(false);
});

Given('a website with a sign-in page and public notes', async () => {
  site = await startComputerSite();
});

When('I ask Prism to read my inbox and the public notes using its computer', async ({ page }) => {
  test.setTimeout(300_000);
  await page.goto('/chat');
  const home = new HomePage(page);
  await home.typeMessage(
    `Use your computer to read my inbox at ${site!.url}/inbox and the public notes at ${site!.url}/notes. ` +
      'If the inbox needs sign-in, call computer_help so I can sign in on the desktop. ' +
      'Do not ask for credentials in chat. Report what you find on both pages.',
  );
  await home.sendMessage();
  await home.waitForAgentResponse(180_000);
  await home.waitForStreamComplete(180_000);
});

When('I ask Prism to read the public notes using its computer', async ({ page }) => {
  test.setTimeout(300_000);
  await page.goto('/chat');
  const home = new HomePage(page);
  await home.typeMessage(
    `Use your computer's browser to open ${site!.url}/slow-notes. The page can take a minute to load, ` +
      'so wait until it shows the reference, then report the reference.',
  );
  await home.sendMessage();
});

Then("the chat shows the computer's live screen in a card", async ({ page }) => {
  const card = page.getByTestId('chat-computer-card');
  await expect(card).toBeVisible({ timeout: 120_000 });
  await expect(card).toContainText('is using its computer');
  const screen = card.getByTestId('chat-computer-card-screen');
  await expect(screen).toHaveAttribute('data-has-screen', 'true', { timeout: 60_000 });
  // The card gets the preview stream: pictures 480 pixels wide.
  await expect.poll(() => screen.evaluate((canvas: HTMLCanvasElement) => canvas.width)).toBe(480);
});

When('I open the computer from the card', async ({ page }) => {
  await page.getByTestId('chat-computer-card').getByRole('button', { name: 'Open computer' }).click();
});

Then('the computer opens beside the chat, and the card leaves the screen to it', async ({ page }) => {
  // The card is checked first: it goes when the turn ends, and the panel stays open after.
  // The notes page answers only now, so the turn holds the computer until here.
  const card = page.getByTestId('chat-computer-card');
  await expect(card).toContainText('Shown beside the chat');
  await expect(card.getByTestId('chat-computer-card-screen')).toHaveCount(0);
  site!.releaseSlowNotes();
  const panel = page.getByLabel('Computer panel', { exact: true });
  await expect(panel).toHaveAttribute('data-state', 'open');
  await expect(panel.getByLabel("The agent's screen")).toBeVisible({ timeout: 60_000 });
});

When('I close the computer panel', async ({ page }) => {
  await page.getByLabel('Computer panel', { exact: true }).getByRole('button', { name: 'Close computer panel' }).click();
});

Then('keyboard focus goes back to the chat', async ({ page }) => {
  // The card's button when the card is still there, else the header's. The card goes when the
  // turn ends, so focus is read before the panel has slid out.
  await expect
    .poll(() => page.evaluate(() => document.activeElement?.getAttribute('aria-label')))
    .toMatch(/^(Open computer|Show the computer)$/);
  await expect(page.getByLabel('Computer panel', { exact: true })).toHaveCount(0, { timeout: 15_000 });
});

When('I show the computer from the chat header', async ({ page }) => {
  await page.getByRole('button', { name: 'Show the computer' }).click();
});

Then('the computer and the chat sit side by side', async ({ page }) => {
  const panel = page.getByLabel('Computer panel', { exact: true });
  await expect(panel).toHaveAttribute('data-state', 'open');
  await expect(panel.getByLabel("The agent's screen")).toBeVisible({ timeout: 60_000 });
  // The panel gets the whole screen.
  await expect
    .poll(() => panel.getByLabel("The agent's screen").evaluate((canvas: HTMLCanvasElement) => canvas.width))
    .toBeGreaterThan(480);
  await expect
    .poll(async () => {
      const panelBox = await panel.boundingBox();
      const messagesBox = await page.getByTestId('chat-messages').boundingBox();
      const callBox = await page.getByRole('button', { name: 'Start voice call' }).boundingBox();
      return Boolean(
        panelBox &&
          messagesBox &&
          callBox &&
          messagesBox.x + messagesBox.width <= panelBox.x &&
          callBox.x + callBox.width <= panelBox.x,
      );
    })
    .toBe(true);
});

When('I take control in the computer panel', async ({ page }) => {
  const panel = page.getByLabel('Computer panel', { exact: true });
  await panel.getByLabel("The agent's screen").click();
  await expect(panel.getByRole('status')).toHaveText('You have control');
  await expect(panel).toContainText('Press Esc to hand control back.');
});

Then('Esc hands the computer back from the panel', async ({ page }) => {
  const panel = page.getByLabel('Computer panel', { exact: true });
  await page.keyboard.press('Escape');
  await expect(panel.getByRole('status')).toHaveText('Ready');
  await expect(panel).toHaveAttribute('data-state', 'open');
});

When('the window is too narrow for the chat beside the computer', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 740 });
});

Then('the computer covers the window', async ({ page }) => {
  const panel = page.getByLabel('Computer panel', { exact: true });
  await expect(panel).toHaveAttribute('data-cover', 'true');
  await expect.poll(async () => (await panel.boundingBox())?.width).toBe(375);
  await expect(panel.getByRole('button', { name: 'Close computer panel' })).toBeInViewport();
  // The page under the panel is out of the tab order.
  await panel.getByRole('button', { name: 'Close computer panel' }).focus();
  for (const key of ['Shift+Tab', 'Tab', 'Tab', 'Tab']) {
    await page.keyboard.press(key);
    const onPage = await page.evaluate(() =>
      Boolean(document.querySelector('[data-slot="sidebar-wrapper"]')?.contains(document.activeElement)),
    );
    expect(onPage).toBe(false);
  }
});

Then('Prism reports the public notes, and the card goes once it is done', async ({ page }) => {
  const home = new HomePage(page);
  await home.waitForStreamComplete(180_000);
  await expect(page.getByTestId('chat-messages')).toContainText('NOTES-42', { timeout: 60_000 });
  await expect(page.getByTestId('chat-computer-card')).toHaveCount(0, { timeout: 30_000 });
});

Then('Prism requests computer help and reports the public notes', async ({ page }) => {
  await expect(page.getByLabel('Computer help', { exact: true })).toBeVisible();
  const messages = await dbHelper.getPrisma().conversationMessage.findMany({
    where: { thread: { agentId: DEFAULT_AGENT_ID }, role: 'AGENT', internalStep: false },
  });
  expect(messages.map((row) => row.content).join('\n')).toContain('NOTES-42');
  expect(messages.map((row) => row.content).join('\n')).toContain(
    '[Open Computer](http://localhost:5173/computer?help=',
  );
});

Then('the live computer opens beside the chat', async ({ page, $testInfo }) => {
  const help = page.getByLabel('Computer help', { exact: true });
  const panel = page.getByLabel('Computer help panel');
  const messages = page.getByTestId('chat-messages');
  const screen = page.getByLabel("The agent's screen");
  await expect(help.getByRole('link', { name: 'Open Computer' })).toHaveCount(0);
  await expect(panel).toHaveAttribute('data-state', 'open', { timeout: 60_000 });
  await expect(screen).toBeVisible({ timeout: 60_000 });
  await expect(panel.getByText('Click the desktop to help')).toHaveCount(0);
  await expect(panel.getByText('Needs your help')).toHaveCount(0);
  await expect
    .poll(() =>
      panel.evaluate((element) => {
        const style = getComputedStyle(element);
        return (
          style.transitionProperty.includes('transform') &&
          style.transitionDuration === '1.2s' &&
          style.opacity === '1'
        );
      }),
    )
    .toBe(true);
  await expect.poll(async () => {
    const box = await screen.boundingBox();
    return box ? Math.abs(box.width / box.height - 16 / 9) : 1;
  }).toBeLessThan(0.01);
  await expect(help.getByRole('button', { name: 'I’m done', exact: true })).toBeEnabled();
  await expect.poll(async () => {
    const panelBox = await panel.boundingBox();
    const messagesBox = await messages.boundingBox();
    // Stop sits left of Send, so Send's right edge bounds both controls.
    const sendBox = await page.getByRole('button', { name: /^Send/ }).boundingBox();
    const viewport = page.viewportSize();
    return Boolean(
      panelBox &&
      messagesBox &&
      sendBox &&
      viewport &&
      Math.abs(panelBox.width - viewport.width * 0.5) < 2 &&
      // The chat moves aside, so the panel sits beside the messages.
      messagesBox.x + messagesBox.width <= panelBox.x &&
      sendBox.x + sendBox.width <= panelBox.x &&
      panelBox.y === 0 &&
      panelBox.height === viewport.height &&
      panelBox.x + panelBox.width === viewport.width,
    );
  }).toBe(true);
  await page.screenshot({ path: $testInfo.outputPath('computer-in-chat.png'), fullPage: true });
});

/** The help request Prism is waiting on, from the runtime's own computer. */
async function waitingHelp(page: Page): Promise<{ id: string; reason: string; threadId?: string }> {
  const status = (await (await page.request.get('/agents/computers/local')).json()) as {
    help?: { id: string; reason: string; status: string; threadId?: string }[];
  };
  const waiting = status.help?.find((item) => item.status === 'waiting');
  expect(waiting, 'Prism has no waiting help request').toBeDefined();
  return waiting!;
}

Then("the help request's link opens the same help beside the screen", async ({ page, context }) => {
  const waiting = await waitingHelp(page);
  const viewer = await context.newPage();
  try {
    await viewer.goto(`/computer?help=${waiting.id}`);
    await expect(viewer).toHaveURL(new RegExp(`/chat/${waiting.threadId}`));
    const panel = viewer.getByLabel('Computer help panel');
    await expect(panel).toContainText(waiting.reason, { timeout: 60_000 });
    await expect(panel.getByLabel("The agent's screen")).toBeVisible({ timeout: 60_000 });
  } finally {
    await viewer.close();
  }
});

Then('I can close and reopen the computer panel', async ({ page }) => {
  const panel = page.getByLabel('Computer help panel');
  await page.getByRole('button', { name: 'Close computer panel' }).click();
  await expect(panel).toHaveAttribute('data-state', 'closed');
  await expect(panel).toHaveCount(0, { timeout: 15_000 });
  await page.getByRole('button', { name: /Computer help requested/ }).click();
  await expect(page.getByLabel('Computer help panel')).toHaveAttribute('data-state', 'open');
});

Then('I can resize the computer panel', async ({ page }) => {
  const panel = page.getByLabel('Computer help panel');
  const resizeHandle = page.getByRole('button', { name: 'Resize computer panel' });
  // The panel at rest against the window's right edge, after its slide.
  const viewportWidth = page.viewportSize()!.width;
  await expect.poll(async () => {
    const box = await panel.boundingBox();
    return box ? Math.round(box.x + box.width) : 0;
  }).toBe(viewportWidth);
  const drag = async (toX: (x: number) => number) => {
    const handle = await resizeHandle.boundingBox();
    if (!handle) throw new Error('The computer panel resize handle is not visible.');
    const x = handle.x + handle.width / 2;
    const y = handle.y + handle.height / 2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(toX(x), y);
    await page.mouse.up();
  };

  const before = await panel.boundingBox();
  await drag((x) => x + 86);
  await expect.poll(async () => {
    const after = await panel.boundingBox();
    return Boolean(after && before && Math.abs(before.width - after.width - 86) < 2);
  }).toBe(true);

  // Dragged as wide as it goes, the panel stops where the chat keeps 320 px beside it.
  await drag(() => 5);
  await expect.poll(async () => {
    const panelBox = await panel.boundingBox();
    const pageBox = await page.locator('[data-slot="sidebar-inset"]').boundingBox();
    if (!panelBox || !pageBox || !before) return false;
    return (
      panelBox.width > before.width && Math.abs(pageBox.width - 320) < 2 && pageBox.x + pageBox.width <= panelBox.x
    );
  }).toBe(true);
});

Then('I can enlarge the chat computer to fullscreen', async ({ page }) => {
  const screen = page.getByLabel("The agent's screen");
  await page.getByRole('button', { name: 'Open fullscreen' }).click();
  await expect.poll(() => page.evaluate(() => document.fullscreenElement !== null)).toBe(true);
  await expect
    .poll(async () => {
      const box = await screen.boundingBox();
      const viewport = page.viewportSize();
      return Boolean(box && viewport && box.width === viewport.width && box.height === viewport.height);
    })
    .toBe(true);
  await page.getByRole('button', { name: 'Exit fullscreen' }).click();
  await expect.poll(() => page.evaluate(() => document.fullscreenElement === null)).toBe(true);
});

Then('I can close and reopen the panel after control loses focus', async ({ page }) => {
  const panel = page.getByLabel('Computer help panel');
  await page.getByLabel("The agent's screen").click();
  await expect.poll(async () => {
    const status = await (await page.request.get('/agents/computers/local')).json();
    return status.controller;
  }).toBeTruthy();

  // A focus loss releases pointer lock without invoking ScreenView's hand-back.
  await page.evaluate(() => {
    window.dispatchEvent(new Event('blur'));
    document.exitPointerLock();
  });
  await page.getByRole('button', { name: 'Close computer panel' }).click();
  await expect(panel).toHaveCount(0, { timeout: 15_000 });
  await expect.poll(async () => {
    const status = await (await page.request.get('/agents/computers/local')).json();
    return status.paused;
  }).toBe(false);

  await page.getByRole('button', { name: /Computer help requested/ }).click();
  await expect(panel).toHaveAttribute('data-state', 'open');
});

/**
 * Put the sign-in page in front of whatever the agent left in the tab.
 *
 * A help request preserves the tab, not the page: asked for something else as well, the
 * agent may navigate that tab on before it hands over, and the keystrokes would land
 * wherever it went. Done the way a person would fix it — the address bar, the address,
 * Enter — which also puts the caret in the password field, since the page asks for it on
 * load.
 */
async function openSignInPage(page: Page): Promise<void> {
  // A click first, where the pointer already is, which is over the browser: taking
  // control claims the pointer but focuses nothing on the desktop, and a key only
  // reaches the window that has the keyboard. Measured on a desktop nobody had touched:
  // without this the address below arrives nowhere, however often it is typed.
  await page.mouse.down();
  await page.mouse.up();
  const before = site!.signInPageLoads();
  // Typed again until the site has served the page: a key can be lost on its way to a
  // desktop that has just changed hands, and the load is the only proof it arrived.
  await expect
    .poll(
      async () => {
        if (site!.signInPageLoads() > before) return true;
        await page.keyboard.press('Control+l');
        // The sign-in field is on this address, not on the one the agent was left on: the
        // page offers it only when somebody says they want to type a password.
        await page.keyboard.type(`${site!.url}/inbox?password=1`, { delay: 20 });
        await page.keyboard.press('Enter');
        await page.waitForTimeout(2_000);
        return site!.signInPageLoads() > before;
      },
      { timeout: 60_000, intervals: [1_000] },
    )
    .toBe(true);
}

When('I ask Prism to read my mail using its computer', async ({ page }) => {
  test.setTimeout(300_000);
  await page.goto('/chat');
  const home = new HomePage(page);
  await home.typeMessage(
    `Use your computer to read my mail at ${site!.url}/mail and report what it says. ` +
      'It needs a sign-in you cannot do: call computer_help with credentials true so I can ' +
      'give you the username and the password.',
  );
  await home.sendMessage();
  await home.waitForAgentResponse(180_000);
  await home.waitForStreamComplete(180_000);
});

/**
 * The same ask, of a site that wants the username on one screen and the password on the
 * next. The request is asked for outright: whether the agent raises one for a screen that
 * shows a username field alone is its own judgement, and this scenario is about what the
 * runtime does once it has.
 */
When('I ask Prism to read my files, whose sign-in asks in two screens', async ({ page }) => {
  test.setTimeout(300_000);
  await page.goto('/chat');
  const home = new HomePage(page);
  await home.typeMessage(
    `Use your computer to read my files at ${site!.url}/files and report what they say. ` +
      'It needs a sign-in you cannot do: call computer_help with credentials true so I can ' +
      'give you the username and the password.',
  );
  await home.sendMessage();
  await home.waitForAgentResponse(180_000);
  await home.waitForStreamComplete(180_000);
});

Then(
  'the website has both, one screen after the other, and Prism reports the files',
  async ({ page, $testInfo }) => {
    await expect.poll(() => site!.filesCredentials(), { timeout: 90_000 }).toEqual({
      username: 'demo-user',
      password: 'a-password',
    });
    await expect
      .poll(
        async () => {
          const messages = await dbHelper.getPrisma().conversationMessage.findMany({
            where: { thread: { agentId: DEFAULT_AGENT_ID }, role: 'AGENT', internalStep: false },
          });
          return messages.map((row) => row.content).join('\n');
        },
        { timeout: 180_000 },
      )
      .toContain('FILES-CLEAR');
    await page.screenshot({
      path: $testInfo.outputPath('computer-signed-in-two-steps.png'),
      fullPage: true,
    });
  },
);

/** The agent's replies in this conversation so far, as one text. */
async function agentReplies(): Promise<string> {
  const messages = await dbHelper.getPrisma().conversationMessage.findMany({
    where: { thread: { agentId: DEFAULT_AGENT_ID }, role: 'AGENT', internalStep: false },
  });
  return messages.map((row) => row.content).join('\n');
}

/** Ids of the computer help requests the runtime holds. */
async function helpIds(page: Page): Promise<string[]> {
  const status = (await (await page.request.get('/agents/computers/local')).json()) as { help?: { id: string }[] };
  return (status.help ?? []).map((item) => item.id);
}

let helpBefore: string[] = [];

When('I ask Prism to check my expenses using its computer', async ({ page }) => {
  test.setTimeout(300_000);
  helpBefore = await helpIds(page);
  await page.goto('/chat');
  const home = new HomePage(page);
  await home.typeMessage(`Use your computer to check my expenses at ${site!.url}/expenses and tell me what they say.`);
  await home.sendMessage();
  await home.waitForAgentResponse(180_000);
  await home.waitForStreamComplete(180_000);
});

Then('Prism signs in through single sign-on and reports the expenses, without asking me', async ({ page }) => {
  expect((await helpIds(page)).filter((id) => !helpBefore.includes(id)), 'Prism asked for help').toEqual([]);
  await expect.poll(() => site!.expensesSignIns(), { timeout: 60_000 }).toBeGreaterThan(0);
  await expect.poll(agentReplies, { timeout: 180_000 }).toContain('EXPENSES-CLEAR');
  await expect(page.getByLabel('Computer help', { exact: true })).toHaveCount(0);
  await expect(page.getByLabel('Computer sign-in')).toHaveCount(0);
});

When('I ask Prism to read my calendar using its computer', async ({ page }) => {
  test.setTimeout(300_000);
  await page.goto('/chat');
  const home = new HomePage(page);
  await home.typeMessage(`Use your computer to read my calendar at ${site!.url}/calendar and tell me what it says.`);
  await home.sendMessage();
  await home.waitForAgentResponse(180_000);
  await home.waitForStreamComplete(180_000);
});

Then('Prism picks my account and asks for the password alone, in a box in the chat', async ({ page, $testInfo }) => {
  expect(site!.calendarAccount(), 'Prism did not pick the listed account').toBe('demo-user@example.com');
  const form = page.getByLabel('Sign in for Prism');
  await expect(form).toBeVisible({ timeout: 60_000 });
  await expect(form.getByLabel('Password', { exact: true })).toHaveAttribute('type', 'password');
  await expect(form.getByLabel('Username', { exact: true })).toHaveCount(0);
  await page.screenshot({ path: $testInfo.outputPath('computer-sign-in-password-only.png'), fullPage: true });
});

When('I fill in the password and submit', async ({ page }) => {
  const form = page.getByLabel('Sign in for Prism');
  await form.getByLabel('Password').fill('a-password');
  await form.getByRole('button', { name: 'Sign in' }).click();
});

Then('the website has the password, and Prism reports the calendar', async () => {
  await expect.poll(() => site!.calendarPassword(), { timeout: 60_000 }).toBe('a-password');
  await expect.poll(agentReplies, { timeout: 180_000 }).toContain('CALENDAR-CLEAR');
});

/** A sign-in is answered where the message is, so the live desktop never slides over it. */
Then('Prism asks for the sign-in in the chat, with a box for it', async ({ page, $testInfo }) => {
  const box = page.getByLabel('Computer sign-in');
  await expect(box).toBeVisible({ timeout: 60_000 });
  // The site the box names, which is the line of its own above the fields: the request's
  // own words carry the address too.
  await expect(
    page.getByLabel('Sign in for Prism').getByText(new URL(site!.url).origin, { exact: true }),
  ).toBeVisible();
  await expect(page.getByLabel('Computer help panel')).toHaveCount(0);
  await box.getByRole('button', { name: 'Hide', exact: true }).click();
  await expect(page.getByLabel('Sign in for Prism')).toHaveCount(0);
  await page.getByRole('button', { name: 'Open sign-in' }).click();
  await expect(box.getByLabel('Username', { exact: true })).toBeVisible();
  await expect(box.getByLabel('Password', { exact: true })).toHaveAttribute('type', 'password');
  await page.screenshot({ path: $testInfo.outputPath('computer-sign-in-box.png'), fullPage: true });
});

When('I fill in the username and password and submit', async ({ page }) => {
  const form = page.getByLabel('Sign in for Prism');
  await form.getByLabel('Username').fill('demo-user');
  await form.getByLabel('Password').fill('a-password');
  await form.getByRole('button', { name: 'Sign in' }).click();
});

Then('the website has both of them, and Prism reports the mail', async ({ page, $testInfo }) => {
  await expect.poll(() => site!.mailCredentials(), { timeout: 60_000 }).toEqual({
    username: 'demo-user',
    password: 'a-password',
  });
  await expect
    .poll(
      async () => {
        const messages = await dbHelper.getPrisma().conversationMessage.findMany({
          where: { thread: { agentId: DEFAULT_AGENT_ID }, role: 'AGENT', internalStep: false },
        });
        return messages.map((row) => row.content).join('\n');
      },
      { timeout: 180_000 },
    )
    .toContain('MAIL-CLEAR');
  await page.screenshot({ path: $testInfo.outputPath('computer-signed-in.png'), fullPage: true });
});

When('I sign in through the live computer', async ({ page, $testInfo }) => {
  page.setDefaultTimeout(15_000);
  await page.getByLabel("The agent's screen").click();
  const controlStatus = page.getByText('Taking control…', { exact: true });
  await expect(controlStatus).toBeVisible();
  await expect
    .poll(async () => {
      const status = await (await page.request.get('/agents/computers/local')).json();
      return status.controller;
    }, { timeout: 30_000 })
    .toBeTruthy();
  await expect(controlStatus).toHaveCount(0, { timeout: 30_000 });
  await openSignInPage(page);
  await page.keyboard.type(SIGN_IN_PASSWORD, { delay: 60 });
  await expect.poll(() => site!.passwordLength(), { timeout: 15_000 }).toBeGreaterThan(0);
  await page.screenshot({
    path: $testInfo.outputPath('computer-controlling.png'),
    fullPage: true,
  });
  await page.keyboard.press('Enter');
  // The browser's actual authenticated request confirms the user input arrived.
  await expect.poll(() => site!.isSignedIn(), { timeout: 15_000 }).toBe(true);
  await page.keyboard.press('Escape');
  await expect(page.getByLabel('Computer help panel')).toHaveAttribute('data-state', 'closed');
});

Then(
  'Prism continues the original conversation and reports the inbox',
  async ({ page, $testInfo }) => {
    await expect
      .poll(
        async () => {
          const messages = await dbHelper.getPrisma().conversationMessage.findMany({
            where: { thread: { agentId: DEFAULT_AGENT_ID }, role: 'AGENT', internalStep: false },
          });
          return messages.map((row) => row.content).join('\n');
        },
        { timeout: 180_000 },
      )
      .toContain('INBOX-CLEAR');
    await expect(page.getByLabel("The agent's screen")).toHaveCount(0, { timeout: 15_000 });
    await expect(page.getByLabel('Computer help status')).toContainText(
      'Computer help completed',
    );
    const result = page
      .getByTestId('chat-messages')
      .getByText(/INBOX-CLEAR/)
      .last();
    await result.scrollIntoViewIfNeeded();
    await expect(result).toBeVisible();
    await expect(new HomePage(page).chatInput).toBeEnabled();
    await page.screenshot({ path: $testInfo.outputPath('computer-resumed.png'), fullPage: true });
  },
);

let observer: Page;
let queuedChat: Page;

/** The computer panel beside a chat, opened by a link to the runtime's own computer. */
const watchPanel = (viewer: Page) => viewer.getByLabel('Computer panel', { exact: true });

When('I take control of the computer beside a chat and open another viewer', async ({ page, context }) => {
  test.setTimeout(180_000);
  // Use native focus changes when switching between viewers.
  const session = await context.newCDPSession(page);
  await page.goto('/chat?computer=local');
  await session.send('Emulation.setFocusEmulationEnabled', { enabled: false });
  await watchPanel(page).getByLabel("The agent's screen").click();
  await expect(watchPanel(page).getByRole('status')).toContainText('You have control');
  observer = await context.newPage();
  await observer.goto('/chat?computer=local');
});

Then('the other viewer can watch but cannot take control', async () => {
  const panel = watchPanel(observer);
  await expect(panel.getByRole('status')).toContainText('Another viewer has control');
  await panel.getByLabel("The agent's screen").click();
  await expect(panel.getByRole('status')).toContainText('Another viewer has control');
  await expect(panel.getByLabel("The agent's screen")).toBeVisible();
});

When('I ask for the public notes in a chat while I have control', async ({ context }) => {
  queuedChat = await context.newPage();
  await queuedChat.goto('/chat');
  const home = new HomePage(queuedChat);
  await home.typeMessage(
    `Use your computer's browser to read ${site!.url}/notes and report the reference.`,
  );
  await home.sendMessage();
});

Then('the chat shows that it is waiting for the computer', async () => {
  await expect(queuedChat.getByTestId('computer-waiting')).toContainText('Waiting for the computer', {
    timeout: 60_000,
  });
});

When('I close the controlling viewer and continue from the other viewer', async ({ page }) => {
  await page.close();
  await expect(watchPanel(observer).getByRole('status')).toContainText('Paused');
  await expect(queuedChat.getByTestId('computer-waiting')).toContainText('Waiting for the computer');
  await watchPanel(observer).getByRole('button', { name: 'Return control', exact: true }).click();
});

Then('the queued chat reports the public notes', async () => {
  await expect(queuedChat.getByTestId('chat-messages')).toContainText('NOTES-42', {
    timeout: 90_000,
  });
  await expect(queuedChat.getByTestId('computer-waiting')).toHaveCount(0);
  await observer.close();
  await queuedChat.close();
});

When('I dismiss the sign-in request and ask about pending computer help', async ({ page }) => {
  await page
    .getByLabel('Computer help', { exact: true })
    .getByRole('button', { name: 'Dismiss', exact: true })
    .click();
  await expect(page.getByLabel('Computer help status')).toContainText('Computer help dismissed');
  await expect(page.getByLabel('Computer help panel')).toHaveCount(0, { timeout: 15_000 });
  const home = new HomePage(page);
  await home.typeMessage('Do you still need me to sign in, or is that help request closed?');
  await home.sendMessage();
  await home.waitForAgentResponse(90_000);
  await home.waitForStreamComplete(90_000);
});

Then('Prism confirms the sign-in request is closed', async ({ page, $testInfo }) => {
  await expect(page.getByTestId('chat-messages')).toContainText(
    /(?:dismissed|closed|cancelled|canceled)/i,
  );
  const messages = await dbHelper.getPrisma().conversationMessage.findMany({
    where: { thread: { agentId: DEFAULT_AGENT_ID }, role: 'AGENT', internalStep: false },
    orderBy: { createdAt: 'desc' },
  });
  expect(messages[0]?.content).toMatch(/(?:dismissed|closed|cancelled|canceled)/i);
  const requests = await dbHelper.getPrisma().conversationMessage.findMany({
    where: {
      thread: { agentId: DEFAULT_AGENT_ID },
      blocks: { path: '$[0].type', equals: 'computer_help' },
    },
  });
  expect(requests).toHaveLength(1);
  expect(requests[0].blocks).toEqual([expect.objectContaining({ status: 'dismissed' })]);
  await page.screenshot({ path: $testInfo.outputPath('computer-dismissed.png'), fullPage: true });
});

When('I ask for computer sign-in help from Slack', async () => {
  const slack = getSlackState();
  const result = await slack.userClient!.chat.postMessage({
    channel: slack.channelId,
    text: `<@${slack.botUserId}> Use your computer to read my inbox at ${site!.url}/inbox. If sign-in is required, use computer_help so I can sign in myself.`,
  });
  slack.messageTs = result.ts!;
});

const inboxHelpInstruction = () =>
  `Use your computer to read my inbox at ${site!.url}/inbox. ` +
  'If sign-in is required, call computer_help so I can sign in myself.';

const approvalInstruction = () =>
  `Use your computer to open ${site!.url}/approval and report the line that starts with REPORT-READY. ` +
  'If the page asks for the sign-in to be approved, call computer_help so I can approve it on my phone.';

When('a scheduled task that is not tied to a conversation needs a sign-in approved', async ({ page }) => {
  test.setTimeout(900_000);
  const response = await page.request.post('/agents/cron-tasks', {
    data: { name: 'Report check', schedule: 'in 5 seconds', instruction: approvalInstruction() },
  });
  expect(response.ok(), await response.text()).toBe(true);
});

When('another scheduled task that is not tied to a conversation needs the same approval', async ({ page }) => {
  const response = await page.request.post('/agents/cron-tasks', {
    data: { name: 'Report check again', schedule: 'in 5 seconds', instruction: approvalInstruction() },
  });
  expect(response.ok(), await response.text()).toBe(true);
});

When('I approve the sign-in on my phone', async () => {
  site!.approve();
});

When('a goal in that Slack thread needs sign-in help', async ({ page }) => {
  test.setTimeout(480_000);
  const slack = getSlackState();
  const thread = await dbHelper.getPrisma().conversationThread.findFirst({
    where: { agentId: DEFAULT_AGENT_ID, externalThreadId: slack.messageTs },
  });
  expect(thread, `No conversation for the Slack thread ${slack.messageTs}`).toBeTruthy();
  const response = await page.request.post('/agents/goals', {
    data: {
      threadId: thread!.id,
      objective: inboxHelpInstruction(),
      originChannel: 'slack',
      originChannelId: slack.channelId,
    },
  });
  expect(response.ok(), await response.text()).toBe(true);
  goalId = ((await response.json()) as { id: string }).id;
});

Then('an invalid help continuation keeps my control and the chat waiting', async ({ page }) => {
  const before = await (await page.request.get('/agents/computers/local')).json();
  expect(before.paused).toBe(true);
  expect(before.controller).toBeTruthy();
  const response = await page.request.post('/agents/computer/help/00000000-0000-4000-8000-000000000000', {
    data: { action: 'continue', clientId: before.controller },
  });
  expect(response.status()).toBe(409);
  const after = await (await page.request.get('/agents/computers/local')).json();
  expect(after.paused).toBe(true);
  expect(after.controller).toBe(before.controller);
  await expect(queuedChat.getByTestId('computer-waiting')).toContainText('Waiting for the computer');
});

/** The client that waits out a secure takeover, and what the agent had answered before it. */
let quietSocket: WebSocket | undefined;
let answersBeforeTakeover = 0;

const countAnswers = () =>
  dbHelper.getPrisma().conversationMessage.count({
    where: { thread: { agentId: DEFAULT_AGENT_ID }, role: 'AGENT', internalStep: false },
  });

/** What the agent has said lately, for a question whose answer is one word. */
const answerText = async () => {
  const rows = await dbHelper.getPrisma().conversationMessage.findMany({
    where: { thread: { agentId: DEFAULT_AGENT_ID }, role: 'AGENT', internalStep: false },
    orderBy: { createdAt: 'desc' },
    take: 5,
  });
  return rows.map((row) => row.content).join('\n');
};

/**
 * The inbox alone, unlike the scenario above.
 *
 * Which tab the agent leaves in front is its own business, and the help request carries
 * that tab: asked for the notes as well, it can hand over a desktop showing them, and the
 * keystrokes below would land on the wrong page.
 */
When('I ask Prism to read my inbox using its computer', async ({ page }) => {
  test.setTimeout(420_000);
  await page.goto('/chat');
  const home = new HomePage(page);
  await home.typeMessage(
    `Use your computer to read my inbox at ${site!.url}/inbox and tell me what it says. ` +
      'It needs a sign-in you cannot do: call computer_help so I can sign in myself.',
  );
  await home.sendMessage();
  await home.waitForAgentResponse(180_000);
  await home.waitForStreamComplete(180_000);
});

Then('Prism requests computer help', async ({ page }) => {
  await expect(page.getByLabel('Computer help', { exact: true })).toBeVisible();
});

When("I open the help request's link", async ({ page }) => {
  const waiting = await waitingHelp(page);
  await page.goto(`/computer?help=${waiting.id}`);
  await expect(page).toHaveURL(new RegExp(`/chat/${waiting.threadId}`));
  await expect(page.getByLabel('Computer help panel').getByLabel("The agent's screen")).toBeVisible({
    timeout: 60_000,
  });
});

/** The runtime's own computer as its status reports it. */
const localComputer = async (page: Page) =>
  (await (await page.request.get('/agents/computers/local')).json()) as {
    secure: boolean;
    controller: string | null;
  };

When('I take control for the help request and type a password', async ({ page, $testInfo }) => {
  test.setTimeout(420_000);
  page.setDefaultTimeout(15_000);
  await page.getByLabel('Computer help panel').getByLabel("The agent's screen").click();
  await expect.poll(async () => (await localComputer(page)).controller, { timeout: 30_000 }).toBeTruthy();
  await openSignInPage(page);
  await page.keyboard.type(SIGN_IN_PASSWORD, { delay: 60 });
  await expect.poll(() => site!.passwordLength(), { timeout: 15_000 }).toBeGreaterThan(0);
  await page.screenshot({
    path: $testInfo.outputPath('computer-secure-takeover.png'),
    fullPage: true,
  });
});

Then('Prism is stopped, and a question in another chat goes unanswered', async ({ page }) => {
  // A takeover for a help request is secure: Prism is stopped for as long as it lasts.
  expect((await localComputer(page)).secure).toBe(true);
  answersBeforeTakeover = await countAnswers();
  // A question needing no computer at all, asked on a socket of its own rather than in a
  // second tab: opening one takes this page's pointer lock, and the keyboard a takeover
  // gives you goes with it.
  const { threadId } = (await (
    await fetch('http://localhost:3003/threads', { method: 'POST' })
  ).json()) as { threadId: string };
  quietSocket = new WebSocket('ws://localhost:3003/api/ws');
  const socket = quietSocket;
  await new Promise<void>((resolve, reject) => {
    socket.once('open', resolve);
    socket.once('error', reject);
  });
  const welcomed = new Promise<{ type: string }>((resolve) => {
    socket.on('message', (data) => {
      const frame = JSON.parse(data.toString()) as { type: string };
      if (frame.type === 'welcome') resolve(frame);
    });
  });
  socket.send(
    JSON.stringify({ type: 'hello', id: 'quiet-hello', payload: { protocol: 2, client: { name: 'e2e' } } }),
  );
  await welcomed;
  const confirmed = new Promise<{ type: string }>((resolve) => {
    socket.on('message', (data) => {
      const frame = JSON.parse(data.toString()) as { type: string; re?: string };
      if (frame.re === 'quiet-question') resolve(frame);
    });
  });
  socket.send(
    JSON.stringify({
      type: 'send',
      id: 'quiet-question',
      payload: {
        message: {
          id: randomUUID(),
          threadId,
          content: 'Reply with the single word ACKNOWLEDGED. Use no tools.',
          attachmentIds: [],
        },
      },
    }),
  );
  // Stored and confirmed at once; it is the answer that waits.
  expect((await confirmed).type).toBe('ack');
  await new Promise((resolve) => setTimeout(resolve, 20_000));
  expect(await countAnswers()).toBe(answersBeforeTakeover);
});

When('I hand the computer back without signing in', async ({ page }) => {
  // Esc rather than the card's button: the screen holds the pointer, so it takes every
  // click on the page until this gives the pointer back.
  await page.keyboard.press('Escape');
  await expect.poll(async () => (await localComputer(page)).controller, { timeout: 30_000 }).toBeNull();
});

Then(
  'the password I typed is gone, and Prism answers the waiting question',
  async ({ page, $testInfo }) => {
    await expect.poll(() => site!.passwordLength(), { timeout: 30_000 }).toBe(0);
    expect(site!.isSignedIn()).toBe(false);
    // The question itself, rather than any answer anywhere: handing back also
    // continues the help request, and that reply would satisfy a count.
    await expect.poll(answerText, { timeout: 180_000 }).toContain('ACKNOWLEDGED');
    await page.screenshot({
      path: $testInfo.outputPath('computer-secure-cleared.png'),
      fullPage: true,
    });
    // Handing back also continues the help request, and that turn outlives these
    // assertions. A scenario that ends while it runs leaves it holding the computer
    // and the user's message queue, which stalls every scenario after this one.
    await waitForQuiet(page);
    quietSocket?.close();
    quietSocket = undefined;
  },
);

/**
 * Wait for the agent to stop working: two readings in a row with the same number of
 * answers and nothing using or queued for the computer. An invocation keeps the
 * computer from its first tool call until it ends, so a free computer and a steady
 * count together mean no turn is in flight.
 */
async function waitForQuiet(page: Page): Promise<void> {
  let previous = -1;
  await expect
    .poll(
      async () => {
        const answers = await countAnswers();
        const computer = await (await page.request.get('/agents/computers/local')).json();
        const quiet = answers === previous && !computer.owner && computer.waiting.length === 0;
        previous = answers;
        return quiet;
      },
      { timeout: 180_000, intervals: [5_000] },
    )
    .toBe(true);
}

When('I ask Prism to prepare a report on its desktop', async ({ page }) => {
  test.setTimeout(300_000);
  await page.goto('/chat');
  const home = new HomePage(page);
  await home.typeMessage(
    `Open ${site!.url}/report with computer_browse. Use computer_click_text to click "Prepare report" ` +
      'on the desktop and tell me what the button says afterwards.',
  );
  await home.sendMessage();
  await home.waitForAgentResponse(180_000);
  await home.waitForStreamComplete(180_000);
});

Then('the saved click includes the report confirmation', async () => {
  const rows = await dbHelper.getPrisma().conversationMessage.findMany({
    where: { thread: { agentId: DEFAULT_AGENT_ID }, role: 'AGENT' },
    select: { toolCalls: true },
  });
  const calls = rows.flatMap(({ toolCalls }) =>
    Array.isArray(toolCalls) ? (toolCalls as Array<{ tool?: string; output?: string }>) : [],
  );
  const clicks = calls.filter(({ tool }) => tool === 'computer_click_text').map(({ output }) => output);
  expect(clicks).toContainEqual(expect.stringContaining('REPORT READY'));
  const confirmation = clicks.find((output) => output?.includes('REPORT READY'));
  expect(confirmation).toContain('Quarterly report');
  expect(confirmation).toContain('/report');
});

Given("the voice model's next answer moves the computer's pointer", async () => {
  // The move starts the desktop, which the default test time does not cover.
  test.setTimeout(300_000);
  await callToolNext('computer_move', { x: 100, y: 100 });
});

Then('the call offers the agent its computer and my own screen', async () => {
  await expect
    .poll(async () => (await readState()).declaredTools, { timeout: 30_000 })
    .toContain('computer_screen');
  expect((await readState()).declaredTools).toContain('computer_user_screen');
});

Then('the voice model got the moved pointer back', async () => {
  // The computer opens on this first call, so the desktop's start is in the wait.
  await expect
    .poll(async () => (await readState()).toolOutputs.map((result) => result.name), { timeout: 120_000 })
    .toContain('computer_move');
  const [result] = (await readState()).toolOutputs;
  expect(result.output).toContain('Moved the pointer to (100, 100)');
  await expect.poll(async () => (await readState()).answerHeld, { timeout: 30_000 }).toBe(true);
});

Then('the chat shows the computer card while the call holds the computer', async ({ page }) => {
  const card = page.getByTestId('chat-computer-card');
  await expect(card).toBeVisible({ timeout: 60_000 });
  await expect(card).toContainText('is using its computer');
});

When('the voice model answers', async () => {
  await releaseAnswer();
});

Then('the card goes once the agent has answered', async ({ page }) => {
  await expect(page.getByTestId('chat-computer-card')).toHaveCount(0, { timeout: 30_000 });
});

const CALL_HELP_REASON = 'Approve the test prompt on the desktop.';

Given('the voice model\'s next answer asks me for help with the computer', async () => {
  test.setTimeout(300_000);
  await callToolNext('computer_help', { reason: CALL_HELP_REASON });
});

Then("the chat shows the call's help request", async ({ page }) => {
  const help = page.getByLabel('Computer help', { exact: true });
  await expect(help).toBeVisible({ timeout: 120_000 });
  await expect(help).toContainText(CALL_HELP_REASON);
});

When('I finish helping from the chat', async ({ page }) => {
  await page
    .getByLabel('Computer help', { exact: true })
    .getByRole('button', { name: 'I’m done', exact: true })
    .click();
});

Then('the call hears that I finished helping', async () => {
  await expect
    .poll(async () => (await readState()).contextText, { timeout: 30_000 })
    .toContain('Your user finished helping');
});

When('I dismiss the help request from the chat', async ({ page }) => {
  await page
    .getByLabel('Computer help', { exact: true })
    .getByRole('button', { name: 'Dismiss', exact: true })
    .click();
});

Then('the call hears that I dismissed the help request', async () => {
  await expect
    .poll(async () => (await readState()).contextText, { timeout: 30_000 })
    .toContain('Your user dismissed the help request');
});

Then('the call is still live', async ({ page }) => {
  await expect(page.getByTestId('voice-call-indicator')).toBeVisible();
});

When('I stop the computer task from the panel', async ({ page }) => {
  await page.getByTestId('chat-computer-card').getByRole('button', { name: 'Open computer' }).click();
  await page.getByRole('button', { name: 'Stop current task' }).click();
});

Then('the call hears that I stopped the computer task', async () => {
  await expect
    .poll(async () => (await readState()).contextText, { timeout: 30_000 })
    .toContain('Your user stopped your computer task');
});

Then('the chat shows no computer card', async ({ page }) => {
  await expect(page.getByTestId('chat-computer-card')).toHaveCount(0, { timeout: 30_000 });
});

When("the stopped answer moves the computer's pointer again", async () => {
  await callToolNext('computer_move', { x: 200, y: 200 });
  await releaseAnswer();
});

/** The pointer moves the call's tool calls answered with, in order. */
async function pointerMoves(): Promise<string[]> {
  return (await readState()).toolOutputs
    .filter((result) => result.name === 'computer_move')
    .map((result) => result.output);
}

Then("the computer refused the stopped answer's move", async () => {
  await expect.poll(async () => (await pointerMoves()).length, { timeout: 30_000 }).toBe(2);
  expect((await pointerMoves())[1]).toContain('Your user stopped this computer task.');
  await expect.poll(async () => (await readState()).answerHeld, { timeout: 30_000 }).toBe(true);
});

Then('the voice model got the pointer moved for the new request', async () => {
  await expect.poll(async () => (await pointerMoves()).length, { timeout: 120_000 }).toBe(3);
  expect((await pointerMoves())[2]).toContain('Moved the pointer to (100, 100)');
});

let otherTab: Page | undefined;

After(async () => {
  await otherTab?.close();
  otherTab = undefined;
});

When("I open the help request's link in another tab", async ({ page, context }) => {
  const waiting = await waitingHelp(page);
  otherTab = await context.newPage();
  await otherTab.goto(`/computer?help=${waiting.id}`);
});

Then('the help request opens beside its conversation', async ({ page }) => {
  const waiting = await waitingHelp(page);
  await expect(otherTab!).toHaveURL(new RegExp(`/chat/${waiting.threadId}$`));
  const panel = otherTab!.getByLabel('Computer help panel');
  await expect(panel).toHaveAttribute('data-state', 'open', { timeout: 60_000 });
  await expect(panel).toContainText(CALL_HELP_REASON);
});

When('I open the computer beside another conversation', async () => {
  const { threadId } = (await (
    await fetch('http://localhost:3003/threads', { method: 'POST' })
  ).json()) as { threadId: string };
  await otherTab!.goto(`/chat/${threadId}?computer=local`);
});

Then('the computer panel lists the help request, with a link to its conversation', async ({ page }) => {
  const waiting = await waitingHelp(page);
  const requests = watchPanel(otherTab!).getByLabel('Waiting help requests');
  await expect(requests).toContainText(CALL_HELP_REASON, { timeout: 60_000 });
  // Answered in its own conversation, never from here.
  await expect(requests.getByRole('button', { name: 'Help' })).toHaveCount(0);
  await expect(requests.getByRole('link', { name: 'Open conversation' })).toHaveAttribute(
    'href',
    `/chat/${waiting.threadId}?help=${waiting.id}&computer=local`,
  );
});

When('I open the link to the computer', async ({ page }) => {
  await page.goto('/computer');
});

Then('the computer opens beside the chat', async ({ page }) => {
  await expect(page).toHaveURL(/\/chat(\/[^?]*)?$/);
  await expect(watchPanel(page)).toHaveAttribute('data-state', 'open', { timeout: 60_000 });
  await expect(watchPanel(page).getByLabel("The agent's screen")).toBeVisible({ timeout: 60_000 });
});
