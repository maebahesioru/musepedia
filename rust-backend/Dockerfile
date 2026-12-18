# Musepedia Rust backend image.
# Build context MUST be the repository root:
#   docker build -f rust-backend/Dockerfile -t musepedia-rust .
# Runtime env: DATABASE_URL (required), PORT=3000,
#   MUSEPEDIA_ADMIN_TOKEN (optional), STATIC_DIR/BLOB_DIR preset below.
FROM oven/bun:1.3.10 AS client
WORKDIR /app
COPY package.json ./
COPY shim ./shim
RUN bun install
COPY client ./client
COPY tsconfig.base.json ./
RUN bun run build:client

FROM rust:1-slim AS build
WORKDIR /src
COPY rust-backend/Cargo.toml rust-backend/Cargo.lock* ./
COPY rust-backend/src ./src
COPY rust-backend/assets ./assets
COPY rust-backend/migrations ./migrations
RUN cargo build --release && cp target/release/musepedia-rust-backend /musepedia-rust-backend

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates fonts-ipaexfont-gothic \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --home /app musepedia
WORKDIR /app
COPY --from=build /musepedia-rust-backend /app/musepedia-rust-backend
COPY --from=client /app/client/dist /app/client/dist
COPY client/src/assets/muse-character-512.jpg client/src/assets/muse-character-180.jpg client/src/assets/og-image-1200x630.jpg /app/assets/
COPY rust-backend/migrations /app/migrations
COPY rust-backend/scripts /app/scripts
RUN chmod -R a+rX /app/client /app/migrations /app/scripts \
    && mkdir -p /data/blobs && chown -R musepedia /data
ENV PORT=3000 STATIC_DIR=/app/client/dist BLOB_DIR=/data/blobs
VOLUME ["/data"]
USER musepedia
EXPOSE 3000
# curl/wget を入れず、バイナリ自身の healthcheck モードで /healthz を叩く。
# Coolify のローリングデプロイが新コンテナの健全性を見て切り替えられる。
HEALTHCHECK --interval=30s --timeout=5s --start-period=40s --retries=3 \
  CMD ["/app/musepedia-rust-backend", "healthcheck"]
CMD ["/app/musepedia-rust-backend"]
