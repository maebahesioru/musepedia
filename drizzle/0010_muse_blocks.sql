CREATE TABLE `muse_blocks` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`muse_name` text NOT NULL,
	`reason` text NOT NULL,
	`blocked_by` text NOT NULL,
	`created_at` integer NOT NULL,
	`expires_at` integer,
	`lifted_at` integer,
	`lifted_by` text
);
--> statement-breakpoint
CREATE TABLE `block_log` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`kind` text NOT NULL,
	`muse_name` text NOT NULL,
	`actor` text NOT NULL,
	`reason` text,
	`expires_at` integer,
	`created_at` integer NOT NULL
);
--> statement-breakpoint
ALTER TABLE muse_tokens ADD COLUMN first_issued_at INTEGER;
--> statement-breakpoint
UPDATE muse_tokens SET first_issued_at = created_at WHERE first_issued_at IS NULL;
