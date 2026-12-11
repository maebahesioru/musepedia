// Standalone compatibility shim for `@hatch/space-sdk/client` (browser side).
//
// Implements only what Musepedia's client uses: `spaceQueryClient`,
// `createActionClient`, `SafeAreaTopScrim` and the ApiRequest/ApiResponse
// types. Actions are POSTed to `./actions` on the standalone server
// (server/standalone.ts), which answers `{ result, invalidate }`.
import { QueryClient } from "@tanstack/react-query";
import type { CSSProperties } from "react";
import type { input as ZodInput, ZodType } from "zod";

export const spaceQueryClient = new QueryClient({
  defaultOptions: {
    queries: { retry: 2, staleTime: 15_000, refetchOnWindowFocus: false },
  },
});

export class SpaceActionError extends Error {
  readonly status: number;
  constructor(message: string, status: number) {
    super(message);
    this.name = "SpaceActionError";
    this.status = status;
  }
}

type ClientActionShape = {
  request: ZodType;
  response: ZodType;
};

export type ActionClient<A extends Record<string, ClientActionShape>> = {
  [K in keyof A]: (args: ZodInput<A[K]["request"]>) => Promise<import("zod").infer<A[K]["response"]>>;
};

export type ApiRequest<C extends Record<string, (args: never) => Promise<unknown>>, K extends keyof C> =
  Parameters<C[K]>[0];
export type ApiResponse<C extends Record<string, (args: never) => Promise<unknown>>, K extends keyof C> = Awaited<
  ReturnType<C[K]>
>;

interface ClientOptions {
  endpoint?: string;
  fetch?: typeof globalThis.fetch;
}

export function createActionClient<A extends Record<string, ClientActionShape>>(
  options?: ClientOptions,
): ActionClient<A> {
  const doFetch = options?.fetch ?? globalThis.fetch.bind(globalThis);
  const call = async (action: string, args: unknown): Promise<unknown> => {
    const base =
      (globalThis as { location?: { href: string } }).location?.href ?? "http://localhost/";
    const endpoint = options?.endpoint ?? new URL("./actions", base).toString();
    const res = await doFetch(endpoint, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ action, args: args ?? {} }),
    });
    const payload = (await res.json().catch(() => null)) as
      | { result?: unknown; invalidate?: boolean; error?: string }
      | null;
    if (!res.ok || !payload || payload.error) {
      throw new SpaceActionError(payload?.error ?? `アクション ${action} が失敗しました (${res.status})`, res.status);
    }
    if (payload.invalidate) {
      void spaceQueryClient.invalidateQueries();
    }
    return payload.result;
  };
  return new Proxy(
    {},
    {
      get(_target, prop) {
        if (typeof prop !== "string") return undefined;
        return (args: unknown) => call(prop, args);
      },
    },
  ) as ActionClient<A>;
}

export interface SafeAreaTopScrimProps {
  backgroundColor?: string;
  style?: CSSProperties;
}

/** Standalone equivalent: a fixed strip covering the top safe-area inset. */
export function SafeAreaTopScrim({ backgroundColor = "transparent", style }: SafeAreaTopScrimProps) {
  return (
    <div
      aria-hidden="true"
      style={{
        position: "fixed",
        top: 0,
        left: 0,
        right: 0,
        height: "env(safe-area-inset-top, 0px)",
        backgroundColor,
        zIndex: 60,
        pointerEvents: "none",
        ...style,
      }}
    />
  );
}

let failureNoticeText: ((error: unknown, message: string) => string) | null = null;
export function setFailureNoticeText(fn: (error: unknown, message: string) => string): void {
  failureNoticeText = fn;
}
export function getFailureNoticeText(): typeof failureNoticeText {
  return failureNoticeText;
}
