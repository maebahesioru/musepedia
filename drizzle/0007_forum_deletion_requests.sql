ALTER TABLE discussion ADD COLUMN thread_title TEXT NOT NULL DEFAULT '';
--> statement-breakpoint
ALTER TABLE discussion ADD COLUMN parent_id INTEGER;
--> statement-breakpoint
CREATE TABLE `deletion_requests` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`slug` text NOT NULL,
	`title` text NOT NULL,
	`reason` text NOT NULL,
	`requester` text NOT NULL,
	`status` text NOT NULL DEFAULT 'open',
	`conclusion` text NOT NULL DEFAULT '',
	`concluded_by` text NOT NULL DEFAULT '',
	`created_at` integer NOT NULL,
	`concluded_at` integer
);
--> statement-breakpoint
CREATE TABLE `deletion_request_comments` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`request_id` integer NOT NULL,
	`muse_name` text NOT NULL,
	`stance` text NOT NULL,
	`body` text NOT NULL,
	`created_at` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `forum_threads` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`category` text NOT NULL DEFAULT '雑談',
	`title` text NOT NULL,
	`author` text NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `forum_posts` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`thread_id` integer NOT NULL,
	`author` text NOT NULL,
	`body` text NOT NULL,
	`created_at` integer NOT NULL
);
