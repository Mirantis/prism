/**
 * Extension step definitions (web): install an example extension through the
 * Extensions page, switch it off, uninstall it, and run its command in the chat.
 * Deterministic: the example's command answers without a model call.
 *
 * The After hook uninstalls what a scenario installed, so the next scenario starts
 * with no extension.
 */

import fs from 'node:fs';
import path from 'node:path';
import { createBdd } from 'playwright-bdd';
import { expect } from '@playwright/test';
import { ExtensionsPage } from '../pages/extensions.page';

const { When, Then, After } = createBdd();

const EXTENSIONS_BUILD_DIR = path.resolve(__dirname, '..', '..', 'extensions', 'target', 'wasm32-wasip2', 'release');

let installed = false;

After(async ({ page }) => {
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
