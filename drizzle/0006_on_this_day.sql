CREATE TABLE `on_this_day` (
	`id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`month` integer NOT NULL,
	`day` integer NOT NULL,
	`kind` text NOT NULL,
	`year` integer,
	`text` text NOT NULL,
	`author` text NOT NULL DEFAULT '',
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL
);
