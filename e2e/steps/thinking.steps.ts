/**
 * Thinking Step Definitions: the folded reasoning above an agent reply.
 */

import { createBdd } from 'playwright-bdd';
import { expect, type Page } from '@playwright/test';

const { When, Then } = createBdd();

/** The newest agent message's Thinking section. */
function thinking(page: Page) {
  return page.locator('[data-message-role="agent"]').last().getByTestId('message-reasoning');
}

/** The thinking text, shown under the trigger once the section is open. */
function thinkingText(page: Page) {
  return thinking(page).locator('p');
}

Then('the reply shows a closed Thinking section above its text', async ({ page }) => {
  const section = thinking(page);
  await expect(section).toBeVisible({ timeout: 30_000 });
  await expect(section.getByRole('button', { name: /^Thinking/ })).toBeVisible();
  await expect(thinkingText(page)).toHaveCount(0);
  // The reply's text comes after the section, whatever words the model chose.
  const textFollows = await page
    .locator('[data-message-role="agent"]')
    .last()
    .evaluate((agent) => {
      const section = agent.querySelector('[data-testid="message-reasoning"]')!;
      const text = [...agent.querySelectorAll('p, li')].find(
        (node) => !section.contains(node) && node.textContent?.trim(),
      );
      if (!text) return false;
      return (section.compareDocumentPosition(text) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
    });
  expect(textFollows).toBe(true);
});

When('I open the Thinking section', async ({ page }) => {
  await thinking(page).getByRole('button', { name: /^Thinking/ }).click();
});

When('I close the Thinking section', async ({ page }) => {
  await thinking(page).getByRole('button', { name: /^Thinking/ }).click();
});

Then('the thinking text is shown', async ({ page }) => {
  await expect(thinkingText(page).first()).toBeVisible();
  await expect(thinkingText(page).first()).not.toHaveText(/^\s*$/);
});

Then('the thinking text is hidden', async ({ page }) => {
  await expect(thinkingText(page)).toHaveCount(0);
});
