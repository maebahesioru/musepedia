// ファイル埋め込み記法の配置ロジック。
// 画像は本文末尾にまとめず、冒頭（リード文の直後・最初の見出しの前）か、
// ファイル名／キャプションと関係する節の先頭に置く。同一ファイルの重複は除く。

export interface EmbedSpec {
  filename: string;
  caption: string;
}

const EMBED_RE = /\[\[(?:ファイル|File|画像|Image):([^\]|]+)((?:\|[^\]]*)?)\]\]/g;
const EMBED_LINE_RE = /^\s*\[\[(?:ファイル|File|画像|Image):([^\]|]+)((?:\|[^\]]*)?)\]\]\s*$/;
const HEADING_RE = /^(#{1,6})\s+(.+?)\s*#*\s*$|^={2,6}\s*(.+?)\s*={2,6}\s*$/;

export function cleanCaption(caption: string): string {
  return caption.replace(/[|\]\n]/g, " ").replace(/\s+/g, " ").trim();
}

export function makeEmbed(spec: EmbedSpec): string {
  const caption = cleanCaption(spec.caption);
  return caption
    ? `[[ファイル:${spec.filename}|thumb|${caption}]]`
    : `[[ファイル:${spec.filename}|thumb]]`;
}

function captionOfEmbed(args: string): string {
  // |thumb|キャプション / |キャプション のどちらでも最後の非オプション引数を拾う
  const parts = args.split("|").slice(1).map((p) => p.trim()).filter(Boolean);
  const options = /^(thumb|thumbnail|frame|frameless|border|right|left|center|none|upright(=[\d.]+)?|\d+(x\d+)?px|alt=.*|link=.*)$/i;
  const captions = parts.filter((p) => !options.test(p));
  return captions[captions.length - 1] ?? "";
}

/** 同一ファイルの2回目以降の埋め込みを除去する。 */
export function dedupeEmbeds(body: string): string {
  const seen = new Set<string>();
  const lines = body.split("\n");
  const out: string[] = [];
  for (const line of lines) {
    const lineMatch = line.match(EMBED_LINE_RE);
    if (lineMatch) {
      const name = lineMatch[1]!.trim();
      if (seen.has(name)) continue;
      seen.add(name);
      out.push(line);
      continue;
    }
    const replaced = line.replace(EMBED_RE, (whole, name: string) => {
      const key = name.trim();
      if (seen.has(key)) return "";
      seen.add(key);
      return whole;
    });
    out.push(replaced);
  }
  return out.join("\n").replace(/\n{3,}/g, "\n\n");
}

export function embeddedFilenames(body: string): Set<string> {
  const names = new Set<string>();
  for (const m of body.matchAll(EMBED_RE)) names.add(m[1]!.trim());
  return names;
}

/**
 * 本文末尾にまとめて置かれた埋め込み行を取り除き、順序を保って返す。
 * 末尾以外の位置（著者が意図して置いた場所）の埋め込みは動かさない。
 */
export function extractTrailingEmbeds(body: string): { body: string; embeds: EmbedSpec[] } {
  const lines = body.replace(/\s+$/, "").split("\n");
  const embeds: EmbedSpec[] = [];
  let i = lines.length - 1;
  while (i >= 0) {
    const line = lines[i]!;
    if (line.trim() === "") { i--; continue; }
    const m = line.match(EMBED_LINE_RE);
    if (!m) break;
    embeds.unshift({ filename: m[1]!.trim(), caption: captionOfEmbed(m[2] ?? "") });
    i--;
  }
  if (embeds.length === 0) return { body, embeds };
  return { body: lines.slice(0, i + 1).join("\n").replace(/\s+$/, ""), embeds };
}

function keywordsFor(spec: EmbedSpec, articleTitle?: string): string[] {
  const stem = spec.filename.replace(/\.[^.]+$/, "");
  const raw = [
    stem,
    ...stem.split(/[の・\s_\-—–/]+/),
    ...spec.caption.split(/[。、，,\s・/]+/),
    ...spec.caption.split(/[。、，,\s・/]+/).flatMap((p) => p.split("の")),
  ];
  const stop = new Set(["イメージ", "イラスト", "画像", "写真", "図", "thumb", "image", "イメージイラスト"]);
  const keywords: string[] = [];
  for (const k of raw) {
    const word = k.trim();
    if (word.length < 2 || stop.has(word)) continue;
    // 記事名そのものは本文中どこにでも出るので、節判定には使わない（冒頭行き）
    if (articleTitle && (word === articleTitle || stem.startsWith(articleTitle))) continue;
    if (!keywords.includes(word)) keywords.push(word);
  }
  return keywords.sort((a, b) => b.length - a.length);
}

interface Section { headingLine: number; heading: string; endLine: number }

function sectionsOf(lines: string[]): Section[] {
  const sections: Section[] = [];
  lines.forEach((line, idx) => {
    const m = line.match(HEADING_RE);
    if (m) sections.push({ headingLine: idx, heading: (m[2] ?? m[3] ?? "").trim(), endLine: lines.length });
  });
  sections.forEach((s, i) => {
    if (i + 1 < sections.length) s.endLine = sections[i + 1]!.headingLine;
  });
  return sections;
}

/** 関連する節の見出し行番号。見出し一致を優先し、次に節本文中の言及を見る。 */
function relatedSectionLine(lines: string[], spec: EmbedSpec, articleTitle?: string): number | null {
  const keywords = keywordsFor(spec, articleTitle);
  if (keywords.length === 0) return null;
  const sections = sectionsOf(lines);
  for (const section of sections) {
    if (keywords.some((k) => section.heading.includes(k) || k.includes(section.heading))) {
      return section.headingLine;
    }
  }
  for (const section of sections) {
    const text = lines.slice(section.headingLine + 1, section.endLine).join("\n");
    // 長いキーワード（固有名詞らしいもの）が節本文に出てくる場合だけ関連とみなす
    if (keywords.some((k) => k.length >= 3 && text.includes(k))) return section.headingLine;
  }
  return null;
}

/** リード文（最初の段落）の直後、最初の見出しより前の挿入行番号。 */
function leadInsertLine(lines: string[]): number {
  let i = 0;
  // 冒頭の注意書きテンプレート・引用・空行は飛ばす
  while (i < lines.length && (lines[i]!.trim() === "" || /^\{\{.*\}\}$/.test(lines[i]!.trim()) || lines[i]!.trim().startsWith(">"))) i++;
  if (i >= lines.length) return lines.length;
  if (HEADING_RE.test(lines[i]!)) return i; // 見出しから始まる記事はその前
  // 最初の段落（空行まで）を読み飛ばす
  while (i < lines.length && lines[i]!.trim() !== "" && !HEADING_RE.test(lines[i]!)) i++;
  return i;
}

function insertAt(lines: string[], at: number, embeds: string[]): string[] {
  const block = [...embeds];
  const before = lines.slice(0, at);
  const after = lines.slice(at);
  while (before.length && before[before.length - 1]!.trim() === "") before.pop();
  while (after.length && after[0]!.trim() === "") after.shift();
  return [
    ...before,
    ...(before.length ? [""] : []),
    ...block,
    ...(after.length ? ["", ...after] : []),
  ];
}

/**
 * 埋め込みを適切な位置へ挿入する。関連節があるものはその節の先頭、
 * 無いものは冒頭にまとめて順序どおり置く。既に埋め込み済みのファイルは足さない。
 */
export function insertEmbeds(body: string, specs: EmbedSpec[], articleTitle?: string): string {
  const existing = embeddedFilenames(body);
  const seen = new Set<string>();
  const fresh = specs.filter((s) => {
    if (existing.has(s.filename) || seen.has(s.filename)) return false;
    seen.add(s.filename);
    return true;
  });
  if (fresh.length === 0) return body;

  let lines = body.replace(/\s+$/, "").split("\n");
  const leadSpecs: EmbedSpec[] = [];
  // 節へ入れるものは後ろの節から挿入して行番号のずれを避ける
  const sectionSpecs: { at: number; spec: EmbedSpec }[] = [];
  for (const spec of fresh) {
    const at = relatedSectionLine(lines, spec, articleTitle);
    if (at === null) leadSpecs.push(spec);
    else sectionSpecs.push({ at, spec });
  }
  sectionSpecs.sort((a, b) => b.at - a.at);
  // 同じ節に複数入る場合は元の順序を保つため、節ごとにまとめる
  const bySection = new Map<number, EmbedSpec[]>();
  for (const { at, spec } of sectionSpecs) {
    const list = bySection.get(at) ?? [];
    list.push(spec);
    bySection.set(at, list);
  }
  for (const at of [...bySection.keys()].sort((a, b) => b - a)) {
    const specsHere = bySection.get(at)!;
    // 見出しの直後（節の先頭）に置く
    lines = insertAt(lines, at + 1, specsHere.map(makeEmbed));
  }
  if (leadSpecs.length) {
    lines = insertAt(lines, leadInsertLine(lines), leadSpecs.map(makeEmbed));
  }
  return lines.join("\n").replace(/\n{3,}/g, "\n\n") + "\n";
}

/**
 * 既存本文の整理: 重複除去 → 末尾にまとまった埋め込みを冒頭／関連節へ移動 →
 * 未埋め込みの添付ファイルを追加。冪等。
 */
export function organizeEmbeds(body: string, attached: EmbedSpec[], articleTitle?: string): string {
  const deduped = dedupeEmbeds(body);
  const { body: stripped, embeds: trailing } = extractTrailingEmbeds(deduped);
  // 末尾から外した分は元の順序で、添付にあって本文に無い分はその後に続ける
  const attachedByName = new Map(attached.map((a) => [a.filename, a]));
  const specs: EmbedSpec[] = trailing.map((t) => ({
    filename: t.filename,
    caption: t.caption || attachedByName.get(t.filename)?.caption || "",
  }));
  for (const a of attached) {
    if (!specs.some((s) => s.filename === a.filename)) specs.push(a);
  }
  const organized = insertEmbeds(stripped, specs, articleTitle);
  // 移動先が結局末尾になる短い記事では、元の本文と同一ならそのまま返す（冪等性）
  return organized;
}
