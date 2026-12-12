ALTER TABLE revisions ADD COLUMN hidden_text INTEGER NOT NULL DEFAULT 0;
--> statement-breakpoint
ALTER TABLE revisions ADD COLUMN hidden_summary INTEGER NOT NULL DEFAULT 0;
--> statement-breakpoint
ALTER TABLE revisions ADD COLUMN hidden_author INTEGER NOT NULL DEFAULT 0;
--> statement-breakpoint
ALTER TABLE revisions ADD COLUMN hidden_by TEXT;
--> statement-breakpoint
ALTER TABLE revisions ADD COLUMN hidden_at INTEGER;
--> statement-breakpoint
ALTER TABLE revisions ADD COLUMN hidden_reason TEXT;
--> statement-breakpoint
CREATE TABLE `wiki_log` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`kind` text NOT NULL,
	`actor` text NOT NULL,
	`title` text NOT NULL DEFAULT '',
	`slug` text NOT NULL DEFAULT '',
	`target_title` text,
	`target_slug` text,
	`detail` text NOT NULL DEFAULT '',
	`reason` text,
	`language` text NOT NULL DEFAULT '',
	`created_at` integer NOT NULL
);
--> statement-breakpoint
CREATE INDEX `wiki_log_kind_created` ON `wiki_log` (`kind`, `created_at`);
--> statement-breakpoint
CREATE INDEX `wiki_log_slug_created` ON `wiki_log` (`slug`, `created_at`);
