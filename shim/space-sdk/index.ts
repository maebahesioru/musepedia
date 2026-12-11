// Standalone compatibility shim for `@hatch/space-sdk` (server side).
//
// Musepedia was originally built as a Muse Space. Its server code
// (server/src/actions.ts) only uses a small slice of the Space SDK:
// `defineAction`, `z`, the `Ctx` / `ActionsModule` types, `ctx.db`,
// `ctx.blobs` and `ctx.invalidateQueries`. This shim provides exactly that
// surface so the very same actions.ts runs unchanged on a plain Bun server
// (see server/standalone.ts). It is NOT the real Muse SDK.
import type { LibSQLDatabase } from "drizzle-orm/libsql";
import { z } from "zod";

export { z };

export type BlobPutData = string | ArrayBuffer | ArrayBufferView | Blob;

export interface BlobPutOptions {
  readonly contentType?: string;
  readonly public?: boolean;
}

export interface BlobUrlOptions {
  readonly expiresInSeconds?: number;
  readonly public?: boolean;
}

export interface BlobMetadata {
  readonly key: string;
  readonly contentType: string;
  readonly size: number;
  readonly sizeBytes: number;
  readonly etag: string;
  readonly visibility: "private" | "public";
  readonly createdAtMs: number;
  readonly updatedAtMs: number;
  readonly public: boolean;
}

export interface BlobClient {
  put(key: string, data: BlobPutData, options?: BlobPutOptions): Promise<void>;
  getUrl(key: string, options?: BlobUrlOptions): Promise<string>;
  delete(key: string): Promise<void>;
  head(key: string): Promise<BlobMetadata | null>;
  list(prefix?: string): Promise<BlobMetadata[]>;
}

export type SpaceDb<TSchema extends Record<string, unknown> = Record<string, never>> = Pick<
  LibSQLDatabase<TSchema>,
  "select" | "insert" | "update" | "delete" | "run" | "all" | "get" | "batch"
>;

export type SpaceDbAccessor = <TSchema extends Record<string, unknown> = Record<string, never>>() => SpaceDb<TSchema>;

export interface Ctx {
  readonly slug: string;
  readonly invocationId: string;
  readonly spaceDir: string;
  readonly db: SpaceDbAccessor;
  readonly blobs: BlobClient;
  invalidateQueries(): void;
}

export interface ActionDefinition<Req extends z.ZodType = z.ZodType, Res extends z.ZodType = z.ZodType> {
  readonly __brand: "@hatch/space-sdk/action/v1";
  readonly request: Req;
  readonly response: Res;
  readonly description?: string;
  readonly handler: (ctx: Ctx, args: z.infer<Req>) => Promise<z.infer<Res>>;
}

export type ActionFactoryInput<Req extends z.ZodType, Res extends z.ZodType> = {
  request: Req;
  response: Res;
  description?: string;
  handler: (ctx: Ctx, args: z.infer<Req>) => Promise<z.infer<Res>>;
};

export function defineAction<Req extends z.ZodType, Res extends z.ZodType>(
  spec: ActionFactoryInput<Req, Res>,
): ActionDefinition<Req, Res> {
  return { __brand: "@hatch/space-sdk/action/v1", ...spec };
}

export type ActionsModule = Record<
  string,
  Omit<ActionDefinition, "handler"> & {
    // Mirrors the real SDK's ActionsModuleFor, which erases per-action types.
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    handler: (ctx: Ctx, args: any) => Promise<any>;
  }
>;
