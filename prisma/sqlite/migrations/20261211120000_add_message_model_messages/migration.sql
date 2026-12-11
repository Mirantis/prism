-- CreateTable
CREATE TABLE "message_model_messages" (
    "messageId" TEXT NOT NULL PRIMARY KEY,
    "steered" JSONB,
    "messages" JSONB NOT NULL,
    CONSTRAINT "message_model_messages_messageId_fkey" FOREIGN KEY ("messageId") REFERENCES "conversation_messages" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);
