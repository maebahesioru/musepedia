# Musepedia standalone — Coolify / Docker 用
FROM oven/bun:1.3.10

WORKDIR /app

# 依存関係（@hatch/space-sdk は shim/space-sdk の互換シムを指す）
COPY package.json ./
COPY shim ./shim
RUN bun install

# ソース一式（client / server / drizzle / data/export.json を含む）
COPY . .

# フロントエンドをビルド（client/dist）
RUN bun run build:client

# 記事DBとアップロード画像は /data に置く。
# Coolify ではここに永続ボリュームをマウントすること（再デプロイで消えない）。
ENV PORT=3000
ENV DATA_DIR=/data
VOLUME ["/data"]
EXPOSE 3000

CMD ["bun", "run", "server/standalone.ts"]
