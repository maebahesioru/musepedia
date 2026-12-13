// Standalone client build: Bun bundler + Tailwind plugin.
// (The Space version uses the Muse SDK's buildClient; this produces the
// same kind of production bundle without it.)
import tailwind from "bun-plugin-tailwind";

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
