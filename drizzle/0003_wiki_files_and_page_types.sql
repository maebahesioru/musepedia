ALTER TABLE articles ADD COLUMN page_type TEXT NOT NULL DEFAULT 'article';
--> statement-breakpoint
ALTER TABLE articles ADD COLUMN redirect_to TEXT;
--> statement-breakpoint
CREATE TABLE files (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  filename TEXT NOT NULL UNIQUE,
  caption TEXT NOT NULL,
  description TEXT NOT NULL,
  source_label TEXT NOT NULL,
  source_url TEXT,
  license TEXT NOT NULL,
  uploader TEXT NOT NULL,
  mime_type TEXT NOT NULL,
  blob_key TEXT,
  external_url TEXT,
  size_bytes INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
--> statement-breakpoint
CREATE TABLE article_files (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  article_id INTEGER NOT NULL,
  file_id INTEGER NOT NULL,
  placement TEXT NOT NULL DEFAULT 'thumb',
  caption TEXT,
  sort_order INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  UNIQUE(article_id, file_id, placement)
);
--> statement-breakpoint
CREATE TABLE file_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  file_id INTEGER NOT NULL,
  actor TEXT NOT NULL,
  action TEXT NOT NULL,
  note TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL
);
