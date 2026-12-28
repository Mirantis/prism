-- CreateTable
CREATE TABLE "groups" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "name" TEXT,
    "you" TEXT NOT NULL,
    "members" JSONB NOT NULL,
    "removed" BOOLEAN NOT NULL DEFAULT false,
    "threadId" TEXT NOT NULL,
    "createdAt" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updatedAt" DATETIME NOT NULL,
    CONSTRAINT "groups_threadId_fkey" FOREIGN KEY ("threadId") REFERENCES "conversation_threads" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);

-- CreateTable
CREATE TABLE "group_messages" (
    "messageId" TEXT NOT NULL PRIMARY KEY,
    "groupId" TEXT NOT NULL,
    "seq" INTEGER,
    "mentions" JSONB NOT NULL,
    "everyone" BOOLEAN NOT NULL DEFAULT false,
    "acted" BOOLEAN NOT NULL DEFAULT false,
    CONSTRAINT "group_messages_messageId_fkey" FOREIGN KEY ("messageId") REFERENCES "conversation_messages" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "group_messages_groupId_fkey" FOREIGN KEY ("groupId") REFERENCES "groups" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);

-- CreateTable
CREATE TABLE "group_outbox" (
    "id" INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT,
    "groupId" TEXT NOT NULL,
    "messageId" TEXT NOT NULL,
    "replyTo" TEXT,
    "createdAt" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT "group_outbox_groupId_fkey" FOREIGN KEY ("groupId") REFERENCES "groups" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "group_outbox_messageId_fkey" FOREIGN KEY ("messageId") REFERENCES "conversation_messages" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);

-- CreateIndex
CREATE UNIQUE INDEX "groups_threadId_key" ON "groups"("threadId");

-- CreateIndex
CREATE INDEX "group_messages_groupId_idx" ON "group_messages"("groupId");

-- CreateIndex
CREATE UNIQUE INDEX "group_outbox_messageId_key" ON "group_outbox"("messageId");

-- CreateIndex
CREATE INDEX "group_outbox_groupId_id_idx" ON "group_outbox"("groupId", "id");
