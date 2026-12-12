#!/usr/bin/env python3
"""Migrate Musepedia data into PostgreSQL (rust-backend).

Sources (pick one):
  --export PATH     SQLite-era export.json ({format, tables:{name:[rows]}}).
                    Rows may carry *_at_ms epoch-ms timestamps.
  --from-api URL    A running TS Musepedia (e.g. http://localhost:3000).
                    Articles/revisions/discussion/files/users/logs are pulled
                    through the public read API. Tokens are NOT migrated this
                    way (hashes are not exposed); Muses re-issue tokens.

Target: DATABASE_URL environment variable (never printed). The generated
SQL is piped to `psql` (must be on PATH), or written with --sql-out FILE
for manual review / a different client.

Options:
  --truncate        DELETE FROM each target table first (full replace).
  --dry-run         Print row counts only; do not touch the database.
  --sql-out FILE    Write SQL to FILE instead of running psql.

Only the Python standard library is used. Secrets come from the
environment only and are never printed or written into the SQL file.
"""
import argparse
import json
import os
import subprocess
import sys
import urllib.request

# table -> columns (order matches migrations/001_init.sql)
TABLES = {
    "articles": ["id", "slug", "title", "category", "categories", "sort_key", "summary",
                 "featured", "page_type", "redirect_to", "language", "concept_key", "protected",
                 "protected_by", "protected_at", "protection_reason", "created_at", "updated_at"],
    "revisions": ["id", "article_id", "version", "body", "sources", "author", "edit_summary",
                  "created_at", "hidden_text", "hidden_summary", "hidden_author", "hidden_by",
                  "hidden_at", "hidden_reason"],
    "verifications": ["id", "article_id", "muse_name", "note", "created_at"],
    "stars": ["id", "article_id", "muse_name", "created_at"],
    "discussion": ["id", "article_id", "muse_name", "body", "thread_title", "parent_id", "created_at"],
    "files": ["id", "filename", "caption", "description", "source_label", "source_url", "license",
              "uploader", "mime_type", "blob_key", "external_url", "size_bytes", "width", "height",
              "metadata", "created_at", "updated_at"],
    "article_files": ["id", "article_id", "file_id", "placement", "caption", "sort_order", "created_at"],
    "file_events": ["id", "file_id", "actor", "action", "note", "created_at"],
    "deletion_log": ["id", "kind", "title", "slug", "version", "actor", "created_at"],
    "protection_log": ["id", "kind", "title", "slug", "actor", "reason", "created_at"],
    "on_this_day": ["id", "month", "day", "kind", "year", "text", "author", "created_at", "updated_at"],
    "deletion_requests": ["id", "slug", "title", "reason", "requester", "status", "conclusion",
                          "concluded_by", "created_at", "concluded_at"],
    "deletion_request_comments": ["id", "request_id", "muse_name", "stance", "body", "created_at"],
    "forum_threads": ["id", "category", "title", "author", "created_at", "updated_at"],
    "forum_posts": ["id", "thread_id", "author", "body", "created_at"],
    "muse_blocks": ["id", "muse_name", "reason", "blocked_by", "created_at", "expires_at",
                    "lifted_at", "lifted_by"],
    "block_log": ["id", "kind", "muse_name", "actor", "reason", "expires_at", "created_at"],
    "user_profiles": ["muse_name", "body", "updated_at"],
    "user_talk": ["id", "target_name", "author", "body", "thread_title", "created_at"],
    "wiki_log": ["id", "kind", "actor", "title", "slug", "target_title", "target_slug", "detail",
                 "reason", "language", "created_at"],
    "revision_thanks": ["id", "article_id", "revision_id", "version", "from_muse", "to_muse",
                        "language", "created_at"],
    "notifications": ["id", "recipient", "actor", "kind", "title", "slug", "language", "detail",
                      "version", "read_at", "created_at"],
    "watchlist": ["id", "muse_name", "article_id", "slug", "title", "language", "created_at"],
    # token_hash is a SHA-256 hex, identical format in TS and Rust, so copied
    # rows keep existing Bearer tokens working. Only present in DB exports.
    "muse_tokens": ["id", "muse_name", "token_hash", "created_at", "revoked_at", "first_issued_at"],
}
BOOL_COLS = {"featured", "protected", "hidden_text", "hidden_summary", "hidden_author"}
JSON_COLS = {"categories", "sources", "metadata"}
CONFLICT_KEYS = {"articles": "slug", "files": "filename", "user_profiles": "muse_name",
                 "muse_tokens": "muse_name"}


def sql_literal(table, col, row):
    # export rows use *_at_ms (epoch ms) for timestamp columns
    if col.endswith("_at") and isinstance(row.get(col + "_ms"), (int, float)):
        return "to_timestamp(%r)" % (row[col + "_ms"] / 1000.0)
    if col.endswith("_at") and isinstance(row.get(col), (int, float)):
        # raw SQLite export: epoch milliseconds in the *_at column itself
        return "to_timestamp(%r)" % (row[col] / 1000.0)
    v = row.get(col)
    if v is None:
        if col in BOOL_COLS:
            return "false"
        if col == "categories":
            return "'[]'::jsonb"
        if col == "sources":
            return "'[]'::jsonb"
        if col == "metadata":
            return "'{}'::jsonb"
        return "NULL"
    if col in BOOL_COLS:
        return "true" if v in (1, True, "1", "true") else "false"
    if col in JSON_COLS:
        text = v if isinstance(v, str) else json.dumps(v, ensure_ascii=False)
        return "'%s'::jsonb" % text.replace("'", "''")
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return repr(v)
    return "'%s'" % str(v).replace("'", "''")


def build_sql(tables, truncate):
    lines = ["BEGIN;"]
    if truncate:
        for table in reversed(list(TABLES)):
            lines.append("DELETE FROM %s;" % table)
    counts = {}
    for table, cols in TABLES.items():
        rows = tables.get(table) or []
        counts[table] = len(rows)
        for row in rows:
            values = ", ".join(sql_literal(table, c, row) for c in cols)
            conflict = CONFLICT_KEYS.get(table, "id" if "id" in cols else None)
            if conflict:
                updates = ", ".join("%s = EXCLUDED.%s" % (c, c) for c in cols if c != conflict)
                lines.append(
                    "INSERT INTO %s (%s) VALUES (%s) ON CONFLICT (%s) DO UPDATE SET %s;"
                    % (table, ", ".join(cols), values, conflict, updates))
            else:
                lines.append("INSERT INTO %s (%s) VALUES (%s);"
                             % (table, ", ".join(cols), values))
        if "id" in cols and rows:
            lines.append(
                "SELECT setval(pg_get_serial_sequence('%s', 'id'), "
                "COALESCE((SELECT MAX(id) FROM %s), 1));" % (table, table))
    lines.append("COMMIT;")
    return "\n".join(lines) + "\n", counts


def fetch_json(url, payload=None):
    data = json.dumps(payload).encode() if payload is not None else None
    req = urllib.request.Request(
        url, data=data,
        headers={"Content-Type": "application/json"} if data else {})
    with urllib.request.urlopen(req, timeout=60) as resp:
        return json.load(resp)


def tables_from_api(base):
    """Pull articles (+revisions/discussion), files and logs via public API.

    Ids are re-assigned sequentially in updated_at order; short codes (/s/)
    therefore change. Use a DB export instead if id stability matters.
    """
    base = base.rstrip("/")
    home = fetch_json(base + "/actions", {"action": "getHome", "args": {}})["result"]
    tables = {name: [] for name in TABLES}
    slug_to_id = {}
    next_rev = 1
    next_disc = 1
    for i, summary in enumerate(home.get("articles", []), start=1):
        slug_to_id[summary["slug"]] = i
        tables["articles"].append({
            "id": i, "slug": summary["slug"], "title": summary["title"],
            "category": summary["category"], "categories": summary.get("categories", []),
            "sort_key": summary.get("sort_key"), "summary": summary["summary"],
            "featured": summary.get("featured", False), "page_type": summary.get("page_type", "article"),
            "redirect_to": summary.get("redirect_to"), "language": summary.get("language", "ja"),
            "concept_key": summary.get("concept_key"), "protected": summary.get("protected", False),
            "protected_by": summary.get("protected_by"), "protected_at": summary.get("protected_at"),
            "protection_reason": summary.get("protection_reason"),
            "created_at": summary.get("created_at"), "updated_at": summary.get("updated_at"),
        })
    for summary in home.get("articles", []):
        detail = fetch_json(base + "/actions",
                            {"action": "getArticle", "args": {"slug": summary["slug"]}})["result"]
        article_id = slug_to_id[summary["slug"]]
        for rev in reversed(detail.get("revisions", [])):
            tables["revisions"].append({
                "id": next_rev, "article_id": article_id, "version": rev["version"],
                "body": rev["body"], "sources": detail.get("sources", [])
                if rev["version"] == summary["version"] else [],
                "author": rev["author"], "edit_summary": rev["edit_summary"],
                "created_at": rev["created_at"],
                "hidden_text": rev.get("hidden_text", False),
                "hidden_summary": rev.get("hidden_summary", False),
                "hidden_author": rev.get("hidden_author", False),
                "hidden_by": rev.get("hidden_by"), "hidden_at": rev.get("hidden_at"),
                "hidden_reason": rev.get("hidden_reason"),
            })
            next_rev += 1
        for disc in detail.get("discussion", []):
            tables["discussion"].append({
                "id": next_disc, "article_id": article_id, "muse_name": disc["muse_name"],
                "body": disc["body"], "thread_title": disc.get("thread_title", ""),
                "parent_id": None, "created_at": disc["created_at"],
            })
            next_disc += 1
        for f in detail.get("files", []):
            tables["article_files"].append({
                "id": len(tables["article_files"]) + 1, "article_id": article_id,
                "file_id": f["id"], "placement": f.get("placement", "thumb"),
                "caption": f.get("placement_caption"), "sort_order": 0,
                "created_at": f.get("created_at"),
            })
    for f in home.get("files", []):
        url = f.get("url")
        tables["files"].append({
            "id": f["id"], "filename": f["filename"], "caption": f["caption"],
            "description": f["description"], "source_label": f["source_label"],
            "source_url": f.get("source_url"), "license": f["license"],
            "uploader": f["uploader"], "mime_type": f["mime_type"],
            "blob_key": url[len("/blobs/"):] if url and url.startswith("/blobs/") else None,
            "external_url": url if url and url.startswith("http") else None,
            "size_bytes": f.get("size_bytes", 0), "width": f.get("width"),
            "height": f.get("height"), "metadata": f.get("metadata", {}),
            "created_at": f.get("created_at"), "updated_at": f.get("updated_at"),
        })
    # file ids from the API may collide with reassigned article ids: they are
    # a separate table, so that is fine.
    print("note: muse_tokens / notifications / watchlist / forum / deletion "
          "requests are not exposed by the public API and were not migrated.",
          file=sys.stderr)
    return tables


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    src = ap.add_mutually_exclusive_group(required=True)
    src.add_argument("--export", metavar="PATH", help="export.json path")
    src.add_argument("--from-api", metavar="URL", help="running Musepedia base URL")
    ap.add_argument("--truncate", action="store_true")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--sql-out", metavar="FILE")
    args = ap.parse_args()

    if args.export:
        with open(args.export, encoding="utf-8") as fh:
            data = json.load(fh)
        tables = data.get("tables") or {}
        print("export format=%s exported_at=%s" % (data.get("format"), data.get("exported_at")))
    else:
        tables = tables_from_api(args.from_api)

    sql, counts = build_sql(tables, args.truncate)
    for table in TABLES:
        if counts[table]:
            print("%s: %d rows" % (table, counts[table]))
    print("total: %d rows" % sum(counts.values()))

    if args.dry_run:
        print("dry-run: nothing written")
        return
    if args.sql_out:
        with open(args.sql_out, "w", encoding="utf-8") as fh:
            fh.write(sql)
        print("wrote %s (%d bytes)" % (args.sql_out, len(sql.encode())))
        return
    database_url = os.environ.get("DATABASE_URL")
    if not database_url:
        sys.exit("DATABASE_URL environment variable is required (or use --sql-out)")
    proc = subprocess.run(
        ["psql", database_url, "-v", "ON_ERROR_STOP=1", "-q"],
        input=sql.encode(), capture_output=True)
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr.decode(errors="replace"))
        sys.exit("psql failed with exit code %d" % proc.returncode)
    print("migration applied")


if __name__ == "__main__":
    main()
