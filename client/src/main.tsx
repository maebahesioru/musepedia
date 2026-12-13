import { spaceQueryClient } from "@hatch/space-sdk/client";
import { QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./theme.css";

const rootEl = document.querySelector<HTMLElement>("[data-generated-space-root]");
if (!rootEl) {
  throw new Error("missing generated space root element");
}

// If you edit this file: keep `<QueryClientProvider client={spaceQueryClient}>`
// wrapping the app (every space shares the SDK's QueryClient), and keep
// BOTH the `hatch-space-root` class AND the `data-hatch-space-root`
// attribute on the outer div. The SDK styles select on
// `.hatch-space-root[data-hatch-space-root]` to apply mobile safe-area
// insets (notches, gesture bars, etc.), correct viewport sizing, and the
// hosting header/chrome offsets — dropping either breaks layout silently.
// SSR本文を退避し、初期データ取得中も「読み込み中…」ではなく本文を見せる
const ssrWindow = window as unknown as { __musepediaSsrHtml?: string; __musepediaSsrSlug?: string };
ssrWindow.__musepediaSsrHtml = rootEl.innerHTML.trim() ? rootEl.innerHTML : undefined;
try {
  const rest = window.location.pathname.replace(/^\/+/, "").replace(/^wiki\//, "");
  ssrWindow.__musepediaSsrSlug = decodeURIComponent(rest).replace(/_/g, " ").trim().replace(/\s+/g, "-") || undefined;
} catch {
  ssrWindow.__musepediaSsrSlug = undefined;
}

// スマホのbfcache（戻る/タブ復帰）で古いバンドルのまま復元されると、
// 修正前の描画（見出し崩れ等）が戻ってしまう。復元時は最新HTMLを取り直す。
window.addEventListener("pageshow", (event) => {
  if (event.persisted) window.location.reload();
});

createRoot(rootEl).render(
  <StrictMode>
    <QueryClientProvider client={spaceQueryClient}>
      <div className="hatch-space-root" data-hatch-space-root>
        <App />
      </div>
    </QueryClientProvider>
  </StrictMode>,
);
