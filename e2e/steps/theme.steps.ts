import { createBdd } from 'playwright-bdd';
import { expect } from '@playwright/test';
import * as dbHelper from '../support/db-helper';
import { getCurrentAgentId } from './common.steps';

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

// Wait for the attribute, which retries until the theme applies, then read the
// page background, which is what a person sees change.
Then('the page shows the {word} theme', async ({ page }, theme: string) => {
  await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
  const background = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  const [r, g, b] = background.match(/\d+/g)!.map(Number);
  const lightness = (r + g + b) / 3;
  if (theme === 'light') expect(lightness).toBeGreaterThan(200);
  else expect(lightness).toBeLessThan(60);
});

Given('a conversation where my message has a heading, bold text and inline code', async () => {
  await dbHelper.createThread(getCurrentAgentId(), {
    messages: [{ role: 'USER', content: '# Release plan\n\nShip it **today** with `npm run build`.' }],
  });
});

// WCAG contrast of each formatted part against what is behind it: the bubble, or
// for inline code its own translucent surface laid over the bubble. A canvas turns
// any CSS color into sRGB and lays one color over another.
Then('the heading, bold text and inline code of my message are readable on it', async ({ page }) => {
  const bubble = page.locator('[data-message-role="user"]').getByText('Release plan').locator('xpath=..');
  await expect(bubble).toBeVisible();
  const ratios = await bubble.evaluate((root) => {
    const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!;
    const paint = (...colors: string[]) => {
      ctx.clearRect(0, 0, 1, 1);
      for (const color of colors) {
        ctx.fillStyle = color;
        ctx.fillRect(0, 0, 1, 1);
      }
      return Array.from(ctx.getImageData(0, 0, 1, 1).data.slice(0, 3));
    };
    const luminance = (rgb: number[]) => {
      const [r, g, b] = rgb.map((v) => {
        const c = v / 255;
        return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const surface = getComputedStyle(root).backgroundColor;
    const ratio = (selector: string) => {
      const style = getComputedStyle(root.querySelector(selector)!);
      const behind = paint(surface, style.backgroundColor);
      const text = paint(`rgb(${behind.join(',')})`, style.color);
      const [hi, lo] = [luminance(text), luminance(behind)].sort((x, y) => y - x);
      return (hi + 0.05) / (lo + 0.05);
    };
    return { heading: ratio('h3'), bold: ratio('strong'), code: ratio('code') };
  });
  expect(ratios.heading).toBeGreaterThanOrEqual(4.5);
  expect(ratios.bold).toBeGreaterThanOrEqual(4.5);
  expect(ratios.code).toBeGreaterThanOrEqual(4.5);
});
