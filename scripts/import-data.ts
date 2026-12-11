// data/export.json を現在のDBへ取り込む手動スクリプト。
//
// 通常は初回起動時に自動で取り込まれる（server/runtime.ts の seedIfEmpty）。
// 既存DBをスナップショットで置き換えたいときだけ --force を付ける。
//
//   bun run import-data            # 記事が空のときだけ取り込む
//   bun run import-data -- --force # 既存データを消して取り込み直す
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import {
  APP_ROOT,
  applyMigrations,
  getClient,
  importExportData,
  seedIfEmpty,
  type ExportData,
} from "../server/runtime";

await applyMigrations();

if (process.argv.includes("--force")) {
  const exportPath = join(APP_ROOT, "data", "export.json");
  if (!existsSync(exportPath)) {
    console.error("data/export.json がありません");
    process.exit(1);
  }
  const data = JSON.parse(await readFile(exportPath, "utf8")) as ExportData;
  const counts = await importExportData(data, { force: true });
  console.log(`force-imported snapshot exported at ${data.exported_at}:`, counts);
} else {
  const rs = await getClient().execute("SELECT COUNT(*) AS n FROM articles");
  console.log(`articles before: ${Number(rs.rows[0]?.n ?? 0)}`);
  console.log(await seedIfEmpty());
}
