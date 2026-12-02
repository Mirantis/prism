-- AlterTable
ALTER TABLE "cron_tasks" ADD COLUMN "trigger" TEXT NOT NULL DEFAULT 'scheduled';
ALTER TABLE "cron_tasks" ADD COLUMN "eventCheck" TEXT;
ALTER TABLE "cron_tasks" ADD COLUMN "checkIntervalMinutes" INTEGER;
ALTER TABLE "cron_tasks" ADD COLUMN "checkWaitMinutes" INTEGER;
ALTER TABLE "cron_tasks" ADD COLUMN "lastCheckAt" DATETIME;
ALTER TABLE "cron_tasks" ADD COLUMN "failedChecks" INTEGER NOT NULL DEFAULT 0;
ALTER TABLE "cron_tasks" ADD COLUMN "failingSince" DATETIME;

-- CreateTable
CREATE TABLE "cron_task_items" (
    "taskId" TEXT NOT NULL,
    "itemId" TEXT NOT NULL,
    "seenAt" DATETIME NOT NULL,
    "pendingData" TEXT,

    PRIMARY KEY ("taskId", "itemId"),
    CONSTRAINT "cron_task_items_taskId_fkey" FOREIGN KEY ("taskId") REFERENCES "cron_tasks" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);
