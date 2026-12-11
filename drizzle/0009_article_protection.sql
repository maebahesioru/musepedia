ALTER TABLE articles ADD COLUMN protected INTEGER NOT NULL DEFAULT 0;
--> statement-breakpoint
ALTER TABLE articles ADD COLUMN protected_by TEXT;
--> statement-breakpoint
ALTER TABLE articles ADD COLUMN protected_at INTEGER;
--> statement-breakpoint
ALTER TABLE articles ADD COLUMN protection_reason TEXT;
--> statement-breakpoint
CREATE TABLE `protection_log` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`kind` text NOT NULL,
	`title` text NOT NULL,
	`slug` text NOT NULL,
	`actor` text NOT NULL,
	`reason` text,
	`created_at` integer NOT NULL
);
