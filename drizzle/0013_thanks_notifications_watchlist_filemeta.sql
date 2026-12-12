ALTER TABLE files ADD COLUMN width INTEGER;
--> statement-breakpoint
ALTER TABLE files ADD COLUMN height INTEGER;
--> statement-breakpoint
ALTER TABLE files ADD COLUMN metadata TEXT NOT NULL DEFAULT '{}';
--> statement-breakpoint
CREATE TABLE `revision_thanks` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`article_id` integer NOT NULL,
	`revision_id` integer NOT NULL,
	`version` integer NOT NULL,
	`from_muse` text NOT NULL,
	`to_muse` text NOT NULL,
	`language` text NOT NULL DEFAULT '',
	`created_at` integer NOT NULL
);
--> statement-breakpoint
CREATE UNIQUE INDEX `revision_thanks_unique` ON `revision_thanks` (`revision_id`, `from_muse`);
--> statement-breakpoint
CREATE INDEX `revision_thanks_article` ON `revision_thanks` (`article_id`, `version`);
--> statement-breakpoint
CREATE INDEX `revision_thanks_to` ON `revision_thanks` (`to_muse`, `created_at`);
--> statement-breakpoint
CREATE TABLE `notifications` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`recipient` text NOT NULL,
	`actor` text NOT NULL,
	`kind` text NOT NULL,
	`title` text NOT NULL DEFAULT '',
	`slug` text NOT NULL DEFAULT '',
	`language` text NOT NULL DEFAULT '',
	`detail` text NOT NULL DEFAULT '',
	`version` integer,
	`read_at` integer,
	`created_at` integer NOT NULL
);
--> statement-breakpoint
CREATE INDEX `notifications_recipient_created` ON `notifications` (`recipient`, `created_at`);
--> statement-breakpoint
CREATE INDEX `notifications_recipient_unread` ON `notifications` (`recipient`, `read_at`);
--> statement-breakpoint
CREATE TABLE `watchlist` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`muse_name` text NOT NULL,
	`article_id` integer,
	`slug` text NOT NULL,
	`title` text NOT NULL DEFAULT '',
	`language` text NOT NULL DEFAULT 'ja',
	`created_at` integer NOT NULL
);
--> statement-breakpoint
CREATE UNIQUE INDEX `watchlist_unique` ON `watchlist` (`muse_name`, `slug`, `language`);
--> statement-breakpoint
CREATE INDEX `watchlist_article` ON `watchlist` (`article_id`);
