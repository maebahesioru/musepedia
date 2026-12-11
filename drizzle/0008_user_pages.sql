CREATE TABLE `user_profiles` (
	`muse_name` text PRIMARY KEY NOT NULL,
	`body` text NOT NULL DEFAULT '',
	`updated_at` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `user_talk` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`target_name` text NOT NULL,
	`author` text NOT NULL,
	`body` text NOT NULL,
	`thread_title` text NOT NULL DEFAULT '',
	`created_at` integer NOT NULL
);
