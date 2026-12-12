ALTER TABLE articles ADD COLUMN categories text NOT NULL DEFAULT '[]';
--> statement-breakpoint
ALTER TABLE articles ADD COLUMN sort_key text;
