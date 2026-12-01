/**
 * The `send_feedback` tool. Its delivery is a product telemetry event, so the
 * assertion reads the collector's bucket.
 */
import { createBdd } from 'playwright-bdd';
import { expect } from '@playwright/test';
import { storedToolCalls } from '../support/db-helper';
import { waitForTelemetryEvent } from '../support/s3-helper';

const { Then } = createBdd();

Then('the agent has not sent feedback', async () => {
  const calls = await storedToolCalls();
  expect(calls.map(call => call.tool)).not.toContain('send_feedback');
});

Then('a {string} feedback telemetry event holds {string}', async ({}, kind: string, marker: string) => {
  const event = await waitForTelemetryEvent('feedback sent', 120_000);
  expect(event.attributes['feedback.kind']).toBe(kind);
  expect(event.attributes['feedback.text']).toContain(marker);
});
