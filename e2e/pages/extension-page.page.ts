/**
 * Extension Page Object — /pages/:extensionId/:page, a page an extension draws.
 *
 * Covers the sidebar link that opens it and the drawn content.
 */

import { Page, Locator } from '@playwright/test';
import { BasePage } from './base.page';

export class ExtensionPageView extends BasePage {
  constructor(page: Page) {
    super(page);
  }

  /** Open the page through its link in the sidebar's Extension pages group. */
  async openFromSidebar(title: string) {
    await this.goto('/');
    await this.page
      .getByRole('group', { name: 'Extension pages', exact: true })
      .getByRole('link', { name: title, exact: true })
      .click();
  }

  get content(): Locator {
    return this.page.getByTestId('extension-page');
  }

  cell(text: string): Locator {
    return this.content.getByRole('cell', { name: text, exact: true }).first();
  }

  button(label: string): Locator {
    return this.content.getByRole('button', { name: label, exact: true });
  }
}
