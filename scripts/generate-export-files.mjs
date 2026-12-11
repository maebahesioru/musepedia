// client/src/exportFiles.ts を生成する。
//
// 「特別:データの書き出し」でダウンロードできるZIPには、Space版の
// フロントエンド／サーバー側アクション／DBスキーマと、外部実行用
// （standalone/）のファイル一式をテキストとして埋め込む必要がある。
// このスクリプトはその埋め込みスナップショットを作る。ソースを変更したら
// 再実行すること:  bun scripts/generate-export-files.mjs
//
// Space内レイアウト（standalone/ がある）と、展開後のパッケージ内
// レイアウト（ファイルが既に配置済み）の両方で動く。
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const inSpace = existsSync(join(root, "standalone", "README.md"));

// [export path, source path in Space layout]
const FILES = [
  ["client/src/App.tsx", "client/src/App.tsx"],
  ["client/src/api.ts", "client/src/api.ts"],
  ["client/src/main.tsx", "client/src/main.tsx"],
  ["client/src/i18n.ts", "client/src/i18n.ts"],
  ["client/src/onthisday.ts", "client/src/onthisday.ts"],
  ["client/src/theme.css", "client/src/theme.css"],
  ["client/src/globals.d.ts", "client/src/globals.d.ts"],
  ["client/src/exporter.ts", "client/src/exporter.ts"],
  ["client/src/zip.ts", "client/src/zip.ts"],
  ["server/src/actions.ts", "server/src/actions.ts"],
  ["server/src/schema.ts", "server/src/schema.ts"],
  ["drizzle/0001_initial.sql", "drizzle/0001_initial.sql"],
  ["drizzle/0002_wiki_tables.sql", "drizzle/0002_wiki_tables.sql"],
  ["drizzle/0003_wiki_files_and_page_types.sql", "drizzle/0003_wiki_files_and_page_types.sql"],
  ["drizzle/0004_article_language_and_concept_key.sql", "drizzle/0004_article_language_and_concept_key.sql"],
  ["drizzle/meta/_journal.json", "drizzle/meta/_journal.json"],
  ["tsconfig.base.json", "tsconfig.base.json"],
  ["docs/DATA-PLAN.md", "DATA-PLAN.md"],
  ["docs/space.json", "space.json"],
  ["scripts/generate-export-files.mjs", "scripts/generate-export-files.mjs"],
  ["README.md", "standalone/README.md"],
  ["Dockerfile", "standalone/Dockerfile"],
  ["docker-compose.yml", "standalone/docker-compose.yml"],
  [".dockerignore", "standalone/.dockerignore"],
  [".gitignore", "standalone/.gitignore"],
  [".env.example", "standalone/.env.example"],
  ["package.json", "standalone/package.json"],
  ["client/index.html", "standalone/client/index.html"],
  ["client/build.mjs", "standalone/client/build.mjs"],
  ["client/tsconfig.json", "standalone/client/tsconfig.json"],
  ["server/standalone.ts", "standalone/server/standalone.ts"],
  ["server/runtime.ts", "standalone/server/runtime.ts"],
  ["server/tsconfig.json", "standalone/server/tsconfig.json"],
  ["shim/space-sdk/package.json", "standalone/shim/space-sdk/package.json"],
  ["shim/space-sdk/index.ts", "standalone/shim/space-sdk/index.ts"],
  ["shim/space-sdk/client.tsx", "standalone/shim/space-sdk/client.tsx"],
  ["scripts/import-data.ts", "standalone/scripts/import-data.ts"],
];

const sourceFiles = {};
let total = 0;
for (const [exportPath, spacePath] of FILES) {
  const sourcePath = inSpace ? spacePath : exportPath;
  const full = join(root, sourcePath);
  if (!existsSync(full)) {
    // docs/ はパッケージ内レイアウトでは任意
    if (!inSpace && exportPath.startsWith("docs/")) continue;
    throw new Error(`missing source file: ${sourcePath}`);
  }
  const content = readFileSync(full, "utf8");
  sourceFiles[exportPath] = content;
  total += content.length;
}

const generatedAt = new Date().toISOString();
const out = [
  "// GENERATED FILE — ソースコード一式ダウンロード用の埋め込みスナップショット。",
  "// Space版では scripts/generate-export-files.mjs が生成し、ダウンロード時は",
  "// client/src/exporter.ts が同じ内容を再生成して同梱する。手で編集しないこと。",
  `export const SOURCE_GENERATED_AT = ${JSON.stringify(generatedAt)};`,
  `export const SOURCE_FILES: Record<string, string> = ${JSON.stringify(sourceFiles)};`,
  "",
].join("\n");

writeFileSync(join(root, "client/src/exportFiles.ts"), out);
console.log(
  `exportFiles.ts generated: ${Object.keys(sourceFiles).length} files, ${(total / 1024).toFixed(0)} KiB, at ${generatedAt} (${inSpace ? "space" : "package"} layout)`,
);
