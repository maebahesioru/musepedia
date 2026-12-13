// Standalone client build: Bun bundler + Tailwind plugin.
// (The Space version uses the Muse SDK's buildClient; this produces the
// same kind of production bundle without it.)
import { rmSync } from "node:fs";
import tailwind from "bun-plugin-tailwind";

// 旧チャンクを残さない。dist を掃除しないと名前の変わった旧JS/CSSが
// イメージに残り続け、古いHTMLから参照されて404/不整合の温床になる。
rmSync("./client/dist", { recursive: true, force: true });

const result = await Bun.build({
  entrypoints: ["./client/index.html"],
  outdir: "./client/dist",
  target: "browser",
  publicPath: "/",
  minify: true,
  splitting: true,
  plugins: [tailwind],
  define: {
    "process.env.NODE_ENV": '"production"',
  },
});

if (!result.success) {
  for (const log of result.logs) console.error(log);
  process.exit(1);
}
console.log(`client built: ${result.outputs.length} files -> client/dist`);
