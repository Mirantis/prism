/**
 * Chat Page Object — chat interface at /chat.
 *
 * The SPA reads agent identity from /agents/me, so there's no agentId
 * in the URL. Selectors mirror web/src/components/chat/*.
 */

import { Page, Locator, Download, expect } from '@playwright/test';
import { BasePage } from './base.page';

/**
 * Agent-bubble count at the moment the current turn's message was sent.
 *
 * The reply is "arrived" once the count exceeds this baseline. Anchoring to
 * send time rather than to each call makes the wait idempotent: two
 * consecutive content assertions about the same reply both pass, instead of
 * the second one demanding a *further* bubble. In concise mode (the e2e
 * default — `verbose` defaults to false and db-helper never sets it) the
 * runtime delivers exactly one bubble per turn, so a snapshot-at-call-time
 * wait could only ever time out.
 *
 * Keyed by Page and held in a WeakMap because step definitions construct a
 * fresh `HomePage` per step, so instance state would not survive.
 */
const sendBaseline = new WeakMap<Page, number>();

export class HomePage extends BasePage {
  readonly chatInput: Locator;
  readonly sendButton: Locator;
  readonly stopButton: Locator;
  readonly fileInput: Locator;
  /** "Recents" sidebar section — only present on the Chat page. */
  readonly recentsSection: Locator;
  /** Each conversation row in the Recents list. */
  readonly recentThreads: Locator;
  /** "New conversation" pen icon button next to the Recents label. */
  readonly newThreadButton: Locator;
  /** "New chat" at the top of the sidebar, shown on every page. */
  readonly sidebarNewChatButton: Locator;
  /**
   * The "agent is working" indicator in the message list, shown while the
   * conversation's turn is running — whoever started it. The runtime says so
   * with a `turn` event, the same signal that shows STOP.
   */
  readonly typingIndicator: Locator;
  /** Shown instead while the message waits behind a turn in another conversation. */
  readonly queuedIndicator: Locator;
  /** Either of the two: the conversation has work under way. */
  readonly workingIndicator: Locator;
  /** Slash-command suggestion popup shown above the composer when "/" is typed. */
  readonly commandPopup: Locator;
  /** Individual rows in the command popup. */
  readonly commandPopupItems: Locator;

  constructor(page: Page) {
    super(page);
    this.chatInput = page.getByPlaceholder('Message your agent...');
    this.sendButton = page.locator('button[type="submit"]');
    // STOP button shown *next to* send while the agent is responding — send
    // stays live so a message can be steered into the running turn.
    this.stopButton = page.getByTestId('chat-stop-button');
    this.typingIndicator = page.getByTestId('chat-typing-indicator');
    this.queuedIndicator = page.getByTestId('chat-queued-indicator');
    this.workingIndicator = this.typingIndicator.or(this.queuedIndicator);
    // Hidden file input behind the paperclip button in ChatInput.
    this.fileInput = page.locator('input[type="file"]');
    this.recentsSection = page.getByTestId('recents');
    this.recentThreads = page.getByTestId('recent-thread');
    this.newThreadButton = page.getByTestId('new-thread');
    this.sidebarNewChatButton = page.getByTestId('sidebar-new-chat');
    this.commandPopup = page.getByTestId('command-popup');
    this.commandPopupItems = page.getByTestId('command-popup-item');
  }

  /** A command popup row matching the given command name (e.g. "/skills"). */
  commandPopupItem(name: string) {
    // The exact name, so "/hello" does not also match "/hello-agent".
    return this.commandPopupItems.filter({ has: this.page.getByText(name, { exact: true }) });
  }

  /** Press a key while the composer is focused (e.g. Tab to autocomplete). */
  async pressKeyInInput(key: string) {
    await this.chatInput.focus();
    await this.page.keyboard.press(key);
  }

  /** Current value of the composer textarea. */
  inputValue() {
    return this.chatInput.inputValue();
  }

  /** The Recents rows listed under one day heading ("Today", "Yesterday", …). */
  recentThreadsInGroup(label: string) {
    return this.recentsSection
      .locator(`[data-testid="recents-group"][data-group="${label}"]`)
      .getByTestId('recent-thread');
  }

  /** A first-message suggestion on an empty conversation, by its title. */
  suggestion(title: string) {
    return this.page.getByTestId('chat-suggestion').filter({ hasText: title });
  }

  /**
   * Send a suggestion and confirm the send went out, on the same terms as
   * `sendMessage()`: the bubble baseline first, then the typing indicator.
   */
  async sendSuggestion(title: string, turnStartTimeout = 30_000) {
    const button = this.suggestion(title);
    await expect(button).toBeEnabled();
    sendBaseline.set(this.page, await this.getAgentMessages().count());
    await button.click();
    await this.waitForTurnStart(turnStartTimeout);
  }

  /**
   * The working indicator, or this turn's reply if it is already in the list. A turn the e2e LLM
   * cache answers (`support/llm-cache.ts`) can end before the indicator is drawn, and its reply
   * shows the same thing.
   */
  private async waitForTurnStart(timeout: number) {
    const reply = this.getAgentMessages().nth(sendBaseline.get(this.page) ?? 0);
    await this.workingIndicator.or(reply).first().waitFor({ state: 'visible', timeout });
  }

  /** Visible Recents row labels, in document (top-to-bottom) order. */
  async recentThreadNames(): Promise<string[]> {
    const texts = await this.recentThreads.allInnerTexts();
    return texts.map((t) => t.trim()).filter(Boolean);
  }

  async navigate() {
    await this.goto('/chat');
    await this.page.waitForLoadState('networkidle');
  }

  async typeMessage(text: string) {
    await this.chatInput.fill(text);
  }

  /**
   * Send the staged message and confirm the runtime took it up.
   *
   * The working indicator appears when the runtime reports the conversation's
   * turn running, or the message queued behind another conversation — so this
   * wait proves the message was stored and scheduled, not only that the page
   * drew it. A reply to this turn shows the same, for a turn that ends before
   * the indicator is drawn. A send that never arrives surfaces here, rather than
   * further down as an empty conversation or a missing thread row. It also makes
   * `waitForStreamComplete()`'s `detached` wait sound: that wait is only
   * meaningful once the turn is known to have started, which either the
   * indicator or the turn's reply shows.
   *
   * The budget covers the round trip to the runtime and the start of the turn.
   *
   * It proves *a* turn is in flight on this conversation, not specifically one
   * for this message: a message sent mid-turn joins the running one.
   *
   * Exception: a slash command. `AgentChat.handleSend` matches the staged text
   * against its command registry and, on a hit, returns before the socket send —
   * the command runs over REST instead. No turn starts, so anchoring on the
   * indicator would hang until the timeout on every `/compact`, `/goal …` and
   * `/skills …`. Those steps assert on what the command itself renders. Text that
   * only *looks* like a command (no registry hit) is sent over the socket like any
   * message; skipping the check for it loses the guarantee and nothing else, and
   * no scenario sends one.
   */
  async sendMessage(turnStartTimeout = 30_000) {
    const staged = (await this.chatInput.inputValue()).trim();
    // Wait for the composer to be sendable *before* snapshotting. ChatInput
    // swaps submit for STOP while a turn is in flight, so click() would
    // auto-wait — and a count taken ahead of that wait would predate the
    // previous turn's reply, letting waitForAgentResponse() return on that
    // stale bubble.
    await this.sendButton.waitFor({ state: 'visible' });
    // Snapshot the bubble count *before* the click so waitForAgentResponse()
    // can tell "this turn's reply landed" from "a further bubble arrived".
    sendBaseline.set(this.page, await this.getAgentMessages().count());
    await this.sendButton.click();
    if (staged.startsWith('/')) return;
    await this.waitForTurnStart(turnStartTimeout);
  }

  /**
   * Block until the agent is demonstrably working. The STOP button only renders
   * while a turn is in flight, so its appearance is the composer's own proof
   * that there is a live turn to cancel or steer.
   */
  async waitForResponding(timeout = 10_000) {
    await this.stopButton.waitFor({ state: 'visible', timeout });
  }

  /** Cancel the in-flight response. */
  async stopResponse(timeout = 10_000) {
    await this.waitForResponding(timeout);
    await this.stopButton.click();
  }

  /**
   * Find a message containing specific text inside the conversation list.
   *
   * Scoped to the message list (data-testid="chat-messages") rather than the
   * whole page: the Recents sidebar shows each thread's title, and a short
   * first message ("hello") is titled verbatim, so an unscoped getByText would
   * also match the sidebar row and trip Playwright's strict-mode check.
   */
  getMessageByText(text: string) {
    return this.page.getByTestId('chat-messages').getByText(text, { exact: false });
  }

  /**
   * Get agent response messages. Each row names its role: `agent`, `user` for
   * this browser's own messages, `participant` for someone else's. Both of the
   * last two are USER messages, and a participant's sits on the left like the
   * agent's, so side alone no longer says who spoke.
   */
  getAgentMessages() {
    return this.page.locator('[data-message-role="agent"]');
  }

  /**
   * Wait for the current turn's agent response to appear.
   *
   * Idempotent: it waits for the bubble count to exceed the baseline taken in
   * `sendMessage()`, so calling it again after the reply has landed returns
   * immediately rather than waiting for another bubble. That is what lets a
   * scenario assert several things about one reply — concise mode delivers a
   * single bubble per turn, so a "count must increase from now" wait would
   * hang for the full timeout on the second assertion.
   *
   * With no recorded baseline (a turn not started via `sendMessage()`, e.g.
   * an autonomous message) it falls back to "at least one agent bubble".
   *
   * The baseline is a bubble *count*, so `navigate()` and `page.reload()`
   * invalidate it — both change the count out from under it, after which this
   * wait can return immediately. Assert a reply before reloading, never after.
   */
  async waitForAgentResponse(timeout = 60_000) {
    const selector = '[data-message-role="agent"]';
    const baseline = sendBaseline.get(this.page) ?? 0;
    await this.page.waitForFunction(
      ({ sel, prevCount }) => {
        return document.querySelectorAll(sel).length > prevCount;
      },
      { sel: selector, prevCount: baseline },
      { timeout },
    );
  }

  /**
   * Wait for the turn to finish — the working indicator goes when the runtime
   * reports the conversation idle.
   *
   * This is the second half of the condition; `sendMessage()` waits for the
   * indicator to appear, without which a `detached` wait is satisfied by a DOM
   * that never had one — a send the socket dropped, say. (It follows that this
   * is only meaningful for a message send: after a slash command there is no
   * turn to wait for, and no step calls it there.) Callers that reach here after `waitForAgentResponse()`
   * may find the turn already finished, which is a correct pass — the turn is
   * known to have started, so the absence means over rather than never began.
   */
  async waitForStreamComplete(timeout = 60_000) {
    await this.queuedIndicator.waitFor({ state: 'detached', timeout });
    await this.typingIndicator.waitFor({ state: 'detached', timeout });
  }

  // ---- File sharing ----

  /**
   * Attach a file via the hidden <input type="file"> (setInputFiles works on
   * hidden inputs and mirrors a real drag-drop/picker selection).
   */
  async attachFile(file: { name: string; mimeType: string; content: string }) {
    await this.fileInput.setInputFiles({
      name: file.name,
      mimeType: file.mimeType,
      buffer: Buffer.from(file.content),
    });
  }

  /** Attach a binary file (zip, image, etc.) via the hidden file input. */
  async attachFileBuffer(file: { name: string; mimeType: string; buffer: Buffer }) {
    await this.fileInput.setInputFiles({
      name: file.name,
      mimeType: file.mimeType,
      buffer: file.buffer,
    });
  }

  /** Composer chips (pending/ready uploads above the textarea). */
  composerAttachment(filename: string) {
    return this.page.getByTestId('composer-attachment').filter({ hasText: filename });
  }

  /** Chips rendered on sent/historical messages: an image, PDF or video chip opens the viewer, any other file downloads. */
  messageAttachment(filename: string) {
    return this.page.getByTestId('message-attachment').filter({ hasText: filename });
  }

  /** Attachment chips that live on an agent (non-user) message — i.e. files
   *  the agent shared, not files the user uploaded. */
  agentMessageAttachment(filename: string) {
    return this.getAgentMessages().getByTestId('message-attachment').filter({ hasText: filename });
  }

  async removeComposerAttachment(filename: string) {
    await this.composerAttachment(filename)
      .getByRole('button', { name: /remove/i })
      .click();
  }

  /** Click a message's attachment chip and capture the resulting download. */
  async downloadAttachment(filename: string): Promise<Download> {
    const [download] = await Promise.all([
      this.page.waitForEvent('download'),
      this.messageAttachment(filename).first().click(),
    ]);
    return download;
  }
}
