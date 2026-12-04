import { createBdd } from 'playwright-bdd';
import { expect } from '@playwright/test';

const { Given, When, Then } = createBdd();

Given('my system prefers a light color scheme', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'light' });
});

When('my system switches to a dark color scheme', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'dark' });
});

When('I choose the {string} theme', async ({ page }, label: string) => {
  await page.getByRole('radiogroup', { name: 'Theme' }).getByRole('radio', { name: label }).click();
});

Then('the chosen theme is {string}', async ({ page }, label: string) => {
  await expect(
    page.getByRole('radiogroup', { name: 'Theme' }).getByRole('radio', { name: label }),
  ).toHaveAttribute('aria-checked', 'true');
});

// The page background is what a person sees change, so the assertion reads it
// rather than the attribute that selects it.
Then('the page shows the {word} theme', async ({ page }, theme: string) => {
  await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
  const background = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  const [r, g, b] = background.match(/\d+/g)!.map(Number);
  const lightness = (r + g + b) / 3;
  if (theme === 'light') expect(lightness).toBeGreaterThan(200);
  else expect(lightness).toBeLessThan(60);
});
