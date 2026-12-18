/**
 * Extension step definitions (web): install an example extension through the
 * Extensions page, switch it off, uninstall it, run its command in the chat, keep
 * its page open in a second tab, and see what its hooks did to the conversation.
 * The examples' commands answer without a model call.
 *
 * The After hook closes that tab and uninstalls what a scenario installed, so the
 * next scenario starts with no extension.
 */

import fs from 'node:fs';
import path from 'node:path';
import { createBdd } from 'playwright-bdd';
import { expect, type Page } from '@playwright/test';
import { ExtensionPageView } from '../pages/extension-page.page';
import { ExtensionsPage } from '../pages/extensions.page';
import { HomePage } from '../pages/home.page';
import * as dbHelper from '../support/db-helper';

const { When, Then, After } = createBdd();

const EXTENSIONS_BUILD_DIR = path.resolve(__dirname, '..', '..', 'extensions', 'target', 'wasm32-wasip2', 'release');

let installed = false;
/** The second tab that holds an extension's page while the first one chats. */
let pageTab: Page | undefined;

function openPage(): ExtensionPageView {
  if (!pageTab) throw new Error('No extension page is open in a second tab');
  return new ExtensionPageView(pageTab);
}

After(async ({ page }) => {
  await pageTab?.close();
  pageTab = undefined;
  if (!installed) return;
  installed = false;
  const res = await page.request.get('/agents/extensions');
  expect(res.ok()).toBe(true);
  const extensions = (await res.json()) as Array<{ id: string; development: boolean }>;
  for (const extension of extensions.filter((e) => !e.development)) {
    const removed = await page.request.delete(`/agents/extensions/${encodeURIComponent(extension.id)}`);
    expect([204, 404]).toContain(removed.status());
  }
});

When('I navigate to the extensions page', async ({ page }) => {
  await new ExtensionsPage(page).navigate();
});

When('I install the example extension {string}', async ({ page }, crate: string) => {
  const file = path.join(EXTENSIONS_BUILD_DIR, `${crate}.wasm`);
  if (!fs.existsSync(file)) {
    throw new Error(`${file} is missing: build the examples with cargo build --release --target wasm32-wasip2 in extensions/`);
  }
  installed = true;
  await new ExtensionsPage(page).install(file);
});

Then('the extension {string} is listed as {string}', async ({ page }, name: string, status: string) => {
  await expect(new ExtensionsPage(page).status(name)).toHaveText(status, { timeout: 10_000 });
});

When('I disable the extension {string}', async ({ page }, name: string) => {
  const extensions = new ExtensionsPage(page);
  await extensions.setEnabled(name, false);
  await expect(extensions.status(name)).toHaveText('Disabled', { timeout: 10_000 });
});

When('I uninstall the extension {string}', async ({ page }, name: string) => {
  const extensions = new ExtensionsPage(page);
  await extensions.uninstall(name);
  await expect(extensions.card(name)).toBeHidden({ timeout: 10_000 });
});

Then('the extensions page says no extension is installed', async ({ page }) => {
  await expect(new ExtensionsPage(page).emptyState).toBeVisible();
});

When('I open the extension page {string} from the sidebar in a second tab', async ({ context }, title: string) => {
  pageTab = await context.newPage();
  await openPage().openFromSidebar(title);
});

Then('the extension page says {string}', async ({}, text: string) => {
  await expect(openPage().content.getByText(text, { exact: true })).toBeVisible({ timeout: 10_000 });
});

Then('the extension page shows a table with the cell {string}', async ({}, text: string) => {
  // The tab is not reloaded: the cell appears when the extension refreshes the page.
  await expect(openPage().cell(text)).toBeVisible({ timeout: 10_000 });
});

When('I press {string} on the extension page', async ({}, label: string) => {
  await openPage().button(label).click();
});

Then('the clock on the extension page advances automatically', async () => {
  const clock = openPage().content.getByText(/^\d{2}:\d{2}:\d{2} UTC$/);
  await expect(clock).toBeVisible();
  const first = await clock.innerText();
  await expect.poll(() => clock.innerText()).not.toBe(first);
});

Then('the worker counter advances on the extension page', async () => {
  const counter = openPage().content.getByText(/^Worker ticks: \d+$/);
  await expect(counter).toBeVisible();
  const ticks = async () => Number((await counter.innerText()).split(': ')[1]);
  const first = await ticks();
  await expect.poll(ticks).toBeGreaterThan(first);
});

When('I send a message that no turn answers', async ({ page }) => {
  await new HomePage(page).sendButton.click();
});

Then('my message fails with {string}', async ({ page }, reason: string) => {
  await expect(page.getByTestId('message-failed')).toContainText(reason, { timeout: 10_000 });
});

Then("the agent answers the extension's request to go on", async () => {
  // The request is a hidden row the runtime stores when the turn ends; the answer
  // is a delivered agent message after it.
  const messages = dbHelper.getPrisma().conversationMessage;
  await expect
    .poll(
      async () => {
        const request = await messages.findFirst({ where: { id: { startsWith: 'extension-continue-' } } });
        if (!request) return false;
        const answer = await messages.findFirst({
          where: { threadId: request.threadId, role: 'AGENT', internalStep: false, createdAt: { gt: request.createdAt } },
        });
        return answer !== null;
      },
      { timeout: 120_000 },
    )
    .toBe(true);
});
