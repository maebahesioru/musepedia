ALTER TABLE articles ADD COLUMN language TEXT NOT NULL DEFAULT 'ja';
--> statement-breakpoint
ALTER TABLE articles ADD COLUMN concept_key TEXT;
