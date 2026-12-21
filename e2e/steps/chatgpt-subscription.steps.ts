/**
 * ChatGPT subscription (`LLM_PROVIDER=chatgpt`) web e2e step definitions.
 *
 * Interactive browser sign-in requires a real ChatGPT account, so the active
 * provider scenarios verify the real Profile card, the OAuth 2.0 + PKCE
 * authorization URL returned by `POST /agents/chatgpt-auth/start`, and the
 * refusal of a pasted address that `POST /agents/chatgpt-auth/complete` returns,
 * also after a reload of the Profile page during a sign-in.
 */

import { createBdd } from 'playwright-bdd';
import { expect, test, type Page } from '@playwright/test';

const { Given, When, Then } = createBdd();

interface ChatGptAuthStatus {
  enabled: boolean;
  signedIn: boolean;
  email: string | null;
  expiresAt: number | null;
  signInPending: boolean;
}

async function fetchStatus(page: Page): Promise<ChatGptAuthStatus> {
  const response = await page.request.get('/agents/chatgpt-auth/status');
  expect(response.ok()).toBe(true);
  return (await response.json()) as ChatGptAuthStatus;
}

Given('the runtime is not configured for the ChatGPT subscription provider', async ({ page }) => {
  const status = await fetchStatus(page);
  test.skip(status.enabled, 'Runtime is configured with LLM_PROVIDER=chatgpt.');
});

Given(
  'the runtime is configured for the ChatGPT subscription provider and not signed in',
  async ({ page }) => {
    const status = await fetchStatus(page);
    test.skip(!status.enabled, 'Runtime is not configured with LLM_PROVIDER=chatgpt.');
    test.skip(status.signedIn, 'Runtime already holds a ChatGPT sign-in.');
    // The scenarios share one runtime. Sign-out ends the attempt an earlier scenario left pending.
    if (status.signInPending) {
      const response = await page.request.post('/agents/chatgpt-auth/sign-out');
      expect(response.ok()).toBe(true);
      expect((await fetchStatus(page)).signInPending).toBe(false);
    }
  },
);

Then('the ChatGPT subscription card is not shown', async ({ page }) => {
  await expect(page.getByText('ChatGPT subscription', { exact: true })).toHaveCount(0);
});

When('I click Sign in with ChatGPT', async ({ page }) => {
  await expect(page.getByText('ChatGPT subscription', { exact: true })).toBeVisible();
  await expect(page.getByText('Not signed in')).toBeVisible();
  // Prevent the browser from opening an external popup tab during the test.
  await page.evaluate(() => {
    window.open = () => null;
  });
  await page.getByRole('button', { name: 'Sign in with ChatGPT' }).click();
});

Then(
  'the ChatGPT subscription card waits for browser sign-in with an OpenAI authorization link',
  async ({ page }) => {
    await expect(page.getByText('Waiting for browser sign-in')).toBeVisible();
    const link = page.getByRole('link', { name: 'open the ChatGPT sign-in page' });
    await expect(link).toBeVisible();
    const href = await link.getAttribute('href');
    expect(href).toBeTruthy();
    const url = new URL(href!);
    expect(`${url.origin}${url.pathname}`).toBe('https://auth.openai.com/api/accounts/authorize');
    expect(url.searchParams.get('code_challenge_method')).toBe('S256');
    expect(url.searchParams.get('scope')).toContain('chatgpt.tokens.use.direct');
    expect(url.searchParams.get('resource')).toBe('https://api.openai.com/v1');
    expect(url.searchParams.get('redirect_uri')).toMatch(/^http:\/\/127\.0\.0\.1:\d+\/auth\/callback$/);
  },
);

Then('the ChatGPT subscription card waits for the address of the page after sign-in', async ({ page }) => {
  await expect(page.getByText('Waiting for browser sign-in')).toBeVisible();
  await expect(page.getByLabel('Address of the page after sign-in')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Finish sign-in' })).toBeVisible();
});

When('I paste a sign-in page address with an unknown state', async ({ page }) => {
  await page
    .getByLabel('Address of the page after sign-in')
    .fill('http://127.0.0.1:3003/auth/callback?code=example-code&state=unknown-state');
  await page.getByRole('button', { name: 'Finish sign-in' }).click();
});

Then('the ChatGPT subscription card shows {string}', async ({ page }, message: string) => {
  const card = page.locator('[data-slot="card"]').filter({
    has: page.getByText('ChatGPT subscription', { exact: true }),
  });
  await expect(card.getByRole('alert')).toHaveText(message);
});
