/**
 * Overview Step Definitions — the setup checklist, whose steps tick off from
 * the agent's own state.
 */

import { createBdd } from 'playwright-bdd';
import { expect, type Page } from '@playwright/test';

const { Given, When, Then } = createBdd();

/** Tasks a scenario created through the API, removed at its end so no job outlives it. */
const createdTaskIds: string[] = [];

const step = (page: Page, key: string) =>
  page.getByTestId('setup-checklist').locator(`[data-testid="setup-step"][data-step="${key}"]`);

When('I navigate to the overview page', async ({ page }) => {
  await page.goto('/');
  await page.waitForLoadState('networkidle');
});

// A click keeps the page, and with it the answers the SPA already holds.
When('I open {string} from the sidebar', async ({ page }, label: string) => {
  const link = page.locator('[data-slot="sidebar"]').first().getByRole('link', { name: label, exact: true });
  await link.click();
  await expect(link).toHaveAttribute('aria-current', 'page');
});

Then('the {string} setup step is done', async ({ page }, key: string) => {
  await expect(step(page, key)).toHaveAttribute('data-done', 'true');
});

Then('the {string} setup step is not done', async ({ page }, key: string) => {
  await expect(step(page, key)).not.toHaveAttribute('data-done', 'true');
});

Then('the {string} setup step is marked as next', async ({ page }, key: string) => {
  await expect(step(page, key).getByText('Next', { exact: true })).toBeVisible();
});

Given('a scheduled task {string} with the schedule {string}', async ({}, name: string, schedule: string) => {
  const res = await fetch(`${process.env.AGENT_RUNTIME_URL}/agents/cron-tasks`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name, schedule, instruction: 'Say hello.' }),
  });
  expect(res.ok).toBe(true);
  const task = (await res.json()) as { id: string };
  createdTaskIds.push(task.id);
});

Given('a webhook subscription {string} with the receiver on', async ({}, name: string) => {
  const runtime = process.env.AGENT_RUNTIME_URL;
  const receiver = await fetch(`${runtime}/agents/webhooks/receiver`, {
    method: 'PATCH',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ enabled: true }),
  });
  expect(receiver.ok).toBe(true);
  const created = await fetch(`${runtime}/agents/webhook-subscriptions`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name, prompt: 'Summarize the alert.', authType: 'none' }),
  });
  expect(created.status).toBe(201);
});

Then('the overview shows the conversation {string} and no setup checklist', async ({ page }, title: string) => {
  // Opened by URL, the page has every answer by now: that step waits for the network to go idle.
  // Opened from the sidebar, it shows the checklist it held until the new answers land.
  await expect(page.getByTestId('overview-recent-conversations').getByText(title)).toBeVisible();
  await expect(page.getByTestId('setup-checklist')).toHaveCount(0);
});

Then('the scheduled tasks created here are removed', async () => {
  for (const id of createdTaskIds.splice(0)) {
    const res = await fetch(`${process.env.AGENT_RUNTIME_URL}/agents/cron-tasks/${id}`, { method: 'DELETE' });
    expect(res.ok).toBe(true);
  }
});
