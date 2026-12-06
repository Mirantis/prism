/**
 * Feedback to the Prism team, from the `send_feedback` tool and the `/feedback`
 * dialog. Its delivery is a product telemetry event, so the assertion reads the
 * collector's bucket.
 */
import { createBdd } from 'playwright-bdd';
import { expect } from '@playwright/test';
import { storedToolCalls } from '../support/db-helper';
import { waitForTelemetryEvent } from '../support/s3-helper';

const { When, Then } = createBdd();

When(
  'I send a {string} saying {string} in the feedback dialog',
  async ({ page }, kind: string, text: string) => {
    const dialog = page.getByRole('dialog', { name: 'Send feedback to the Prism team' });
    await dialog.getByLabel('Kind').click();
    await page.getByRole('option', { name: kind }).click();
    await dialog.getByLabel('Message').fill(text);
    await dialog.getByRole('button', { name: 'Send' }).click();
    await expect(dialog).toBeHidden({ timeout: 30_000 });
  },
);

Then('the agent has not sent feedback', async () => {
  const calls = await storedToolCalls();
  expect(calls.map(call => call.tool)).not.toContain('send_feedback');
});

Then('a {string} feedback telemetry event holds {string}', async ({}, kind: string, marker: string) => {
  const event = await waitForTelemetryEvent('feedback sent', 120_000);
  expect(event.attributes['feedback.kind']).toBe(kind);
  expect(event.attributes['feedback.text']).toContain(marker);
});
