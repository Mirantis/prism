/**
 * Replayed-thinking step definitions.
 *
 * The first turn runs against the real model so its reply holds a thinking block
 * the API signed. The scenario then changes the first user message in the
 * database, where the next turn's history replay reads it, and the follow-up
 * runs against the real model again. The telemetry assertions go through the
 * OTLP collector → MinIO pipeline.
 */

import { createBdd } from "playwright-bdd";
import { expect } from "@playwright/test";
import * as dbHelper from "../support/db-helper";
import {
  getTelemetryEvents,
  waitForTelemetryEvent,
} from "../support/s3-helper";
import { HomePage } from "../pages/home.page";
import { DEFAULT_AGENT_ID } from "../fixtures/test-data";

const { When, Then } = createBdd();

const DROPPED = "thinking blocks dropped";
const HANDLED = "chat message handled";
const EDIT = " Answer in English.";

/** Whether a stored model message list holds a reasoning part with a signature. */
function hasSignedReasoning(messages: unknown): boolean {
  const text = JSON.stringify(messages);
  return text.includes('"type":"reasoning"') && text.includes('"signature"');
}

Then("the agent's reply holds a signed thinking block", async ({ page }) => {
  await new HomePage(page).waitForStreamComplete(120_000);
  const prisma = dbHelper.getPrisma();
  await expect
    .poll(
      async () => {
        const rows = await prisma.messageModelMessages.findMany({
          where: {
            message: { thread: { agentId: DEFAULT_AGENT_ID }, role: "AGENT" },
          },
        });
        return rows.some((row) => hasSignedReasoning(row.messages));
      },
      { timeout: 30_000 },
    )
    .toBe(true);
});

When(
  "the first message of the conversation changes in the stored history",
  async () => {
    const prisma = dbHelper.getPrisma();
    const first = await prisma.conversationMessage.findFirstOrThrow({
      where: { thread: { agentId: DEFAULT_AGENT_ID }, role: "USER" },
      orderBy: { createdAt: "asc" },
    });
    await prisma.conversationMessage.update({
      where: { id: first.id },
      data: { content: first.content + EDIT },
    });
    // A stored step can hold the user's message as the model read it; change it there too.
    const quoted = JSON.stringify(first.content).slice(1, -1);
    const replaced = JSON.stringify(first.content + EDIT).slice(1, -1);
    const rows = await prisma.messageModelMessages.findMany({
      where: { message: { threadId: first.threadId } },
    });
    for (const row of rows) {
      const messages = row.messages as Array<{ role: string }>;
      const edited = messages.map((message) =>
        message.role === "user"
          ? JSON.parse(JSON.stringify(message).split(quoted).join(replaced))
          : message,
      );
      if (JSON.stringify(edited) === JSON.stringify(messages)) continue;
      await prisma.messageModelMessages.update({
        where: { messageId: row.messageId },
        data: { messages: edited },
      });
    }
  },
);

Then(
  "the runtime records that thinking was dropped for a changed conversation",
  async () => {
    const event = await waitForTelemetryEvent(DROPPED, 15_000);
    expect(event.attributes.path).toMatch(/^messages\.\d+\.content\.\d+$/);
    expect(Number(event.attributes.dropped_steps)).toBeGreaterThan(0);
    expect(event.attributes["thread.id"]).toBeTruthy();
  },
);

Then("the runtime records no dropped thinking", async () => {
  // Each turn sends "chat message handled" after its model call, so once both
  // turns' events are in the bucket a drop event would be there too.
  await expect
    .poll(
      async () =>
        (await getTelemetryEvents()).filter(
          (event) => event.eventName === HANDLED,
        ).length,
      { timeout: 15_000 },
    )
    .toBeGreaterThanOrEqual(2);
  const events = await getTelemetryEvents();
  expect(events.filter((event) => event.eventName === DROPPED)).toEqual([]);
});
