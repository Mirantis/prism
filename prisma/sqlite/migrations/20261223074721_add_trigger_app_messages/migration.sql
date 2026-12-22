-- AlterTable
ALTER TABLE "slack_heartbeat_triggers" ADD COLUMN "include_app_messages" BOOLEAN NOT NULL DEFAULT true;
