/**
 * Channels Page Object — /channels.
 *
 * The SPA reads the Slack workspace from env (SLACK_BOT_TOKEN,
 * validated via auth.test on runtime boot), so there is no in-UI
 * "Configure Slack" flow. This page object just waits for the
 * configured branch to render and exposes the "Get Channel Link Code"
 * affordance used by the slack-channel e2e flow.
 */

import { Page } from '@playwright/test';
import { BasePage } from './base.page';

export class ChannelsPage extends BasePage {
  constructor(page: Page) {
    super(page);
  }

  async navigate() {
    await this.goto('/channels');
    await this.page.waitForLoadState('networkidle');
  }

  /**
   * Wait for the configured-Slack branch of /channels to render. The
   * workspace is set up automatically from env; this is just a
   * readiness check (the `botToken` arg is ignored, kept for call-site
   * compatibility with the @slack Before hook).
   */
  async configureSlack(_botToken: string) {
    // The "Slack" h3 only renders in the configured branch of /channels;
    // the empty-state card shows "No Slack workspace configured" instead.
    await this.page
      .getByRole('heading', { name: 'Slack', level: 3 })
      .waitFor({ timeout: 15_000 });
  }

  /**
   * Click "Add channel" and return the 6-char hex code from the
   * .font-mono.text-2xl block that appears. Always available — works whether or
   * not channels are already linked (the multi-channel flow).
   */
  async getChannelLinkCode(): Promise<string> {
    await this.page.getByRole('button', { name: 'Add channel' }).click();
    const codeEl = this.page.locator('.font-mono.text-2xl');
    await codeEl.waitFor({ timeout: 10_000 });
    const code = await codeEl.textContent();
    if (!code) throw new Error('Channel link code not found');
    return code.trim();
  }

  /** The table row for a linked channel, located by its (#-prefixed) name. */
  private channelRow(channelName: string) {
    return this.page.getByRole('row').filter({ hasText: channelName });
  }

  /** True if the named channel's row shows the ★ Main badge. */
  async isChannelMain(channelName: string): Promise<boolean> {
    return this.channelRow(channelName).getByText('Main', { exact: true }).isVisible();
  }

  /** Click "Set main" in the named channel's row and wait for its ★ Main badge. */
  async setChannelAsMain(channelName: string) {
    const row = this.channelRow(channelName);
    await row.getByRole('button', { name: 'Set main' }).click();
    await row.getByText('Main', { exact: true }).waitFor({ timeout: 15_000 });
  }

  /** The heartbeat trigger row's switch for other apps' messages. */
  get appMessagesSwitch() {
    return this.page.getByRole('row').getByRole('switch', { name: "Other apps' messages" });
  }

  /** Add a heartbeat trigger for the channel, with the form's defaults, and wait for its row. */
  async addHeartbeatTrigger(channelId: string) {
    await this.page.getByRole('button', { name: 'Add trigger' }).click();
    await this.page.getByLabel('Channel ID').fill(channelId);
    await this.page.getByRole('button', { name: 'Add', exact: true }).click();
    await this.appMessagesSwitch.waitFor({ timeout: 15_000 });
  }

  /**
   * Unlink the single linked channel: click its "Unlink" button, confirm in
   * the "Delete channel" dialog, and wait for the dialog to close (the
   * confirm button is unique to the open dialog). Assumes exactly one linked
   * channel and Team Mode (so the only "Unlink" button is the channel's).
   */
  async unlinkChannel() {
    await this.page.getByRole('button', { name: 'Unlink' }).first().click();
    const confirm = this.page.getByRole('button', { name: 'Delete' });
    await confirm.click();
    await confirm.waitFor({ state: 'detached', timeout: 15_000 });
  }
}
