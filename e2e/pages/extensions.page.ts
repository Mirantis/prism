/**
 * Extensions Page Object — /extensions.
 *
 * Covers the install button, each extension's card (status, enable switch,
 * uninstall with its confirmation) and the empty state.
 */

import { Page, Locator } from '@playwright/test';
import { BasePage } from './base.page';

export class ExtensionsPage extends BasePage {
  constructor(page: Page) {
    super(page);
  }

  async navigate() {
    await this.goto('/extensions');
    await this.page.waitForLoadState('networkidle');
  }

  get installButton(): Locator {
    return this.page.getByRole('button', { name: 'Install extension', exact: true });
  }

  get emptyState(): Locator {
    return this.page.getByText('No extensions installed', { exact: true });
  }

  /** The card of one extension, by the name its details give. */
  card(name: string): Locator {
    return this.page.getByLabel(`Extension ${name}`, { exact: true });
  }

  status(name: string): Locator {
    return this.card(name).getByTestId('extension-status');
  }

  /** Choose the file through the install button's file chooser. */
  async install(file: string) {
    const chooser = this.page.waitForEvent('filechooser');
    await this.installButton.click();
    await (await chooser).setFiles(file);
  }

  async setEnabled(name: string, enabled: boolean) {
    const toggle = this.card(name).getByRole('switch', { name: `Enable ${name}`, exact: true });
    if ((await toggle.isChecked()) === enabled) return;
    await toggle.click();
  }

  /** Uninstall, confirming in the dialog the page opens. */
  async uninstall(name: string) {
    await this.card(name).getByRole('button', { name: `Uninstall ${name}`, exact: true }).click();
    await this.page.getByRole('alertdialog').getByRole('button', { name: 'Uninstall', exact: true }).click();
  }
}
