/**
 * Coding agent subscription usage step definitions.
 *
 * The scenarios read what the runtime reports at `GET /agents/coding-agents/usage` and
 * what the Profile page's Coding agents card shows for each agent.
 */

import { createBdd } from 'playwright-bdd';
import { expect, test, type APIRequestContext } from '@playwright/test';

const { Given, Then } = createBdd();

interface CodingAgentRow {
  name: string;
  account: { plan: string; email: string } | null;
}

async function codingAgents(request: APIRequestContext): Promise<CodingAgentRow[]> {
  const response = await request.get('/agents/coding-agents');
  expect(response.ok()).toBe(true);
  return ((await response.json()) as { agents: CodingAgentRow[] }).agents;
}

Given('no coding agent holds a subscription login', async ({ request }) => {
  const signedIn = (await codingAgents(request)).filter((row) => row.account !== null);
  test.skip(
    signedIn.length > 0,
    `${signedIn.map((row) => row.name).join(', ')} holds a saved subscription login, whose plan can report usage.`,
  );
});

Then("the runtime reports no coding agent's plan usage", async ({ request }) => {
  const response = await request.get('/agents/coding-agents/usage');
  expect(response.ok()).toBe(true);
  expect(await response.json()).toEqual({ agents: [] });
});

Then('no coding agent on the Profile page shows how much of its plan is used', async ({ page }) => {
  const rows = await codingAgents(page.request);
  expect(rows.length).toBeGreaterThan(0);
  for (const { name } of rows) {
    const row = page.getByRole('listitem', { name });
    await expect(row).toBeVisible();
    await expect(row).not.toContainText(/\d+% used/);
  }
});
