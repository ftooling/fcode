// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Sanitized GFM markdown renderer for the desktop chat transcript.
//!
//! Security model: raw HTML in the source is never passed through. Inline
//! parsing works on the raw text and escapes every plain-text run, so the
//! only tags in the output are the ones this module generates itself. Links
//! and images are emitted only for absolute `http://` / `https://` URLs;
//! anything else (`javascript:`, `data:`, relative URLs, ...) degrades to
//! its plain link text with the dangerous destination dropped entirely.

const ARTIFACT_KINDS: Record<string, string> = {
  html: "html",
  htm: "html",
  svg: "svg",
  mermaid: "mermaid",
  mmd: "mermaid",
};

const KEYWORDS = new Set([
  "async", "await", "break", "case", "catch", "class", "const", "continue",
  "default", "delete", "do", "else", "export", "extends", "false", "finally",
  "for", "from", "function", "get", "if", "import", "in", "instanceof",
  "let", "new", "null", "of", "return", "set", "static", "super", "switch",
  "this", "throw", "true", "try", "typeof", "undefined", "var", "void",
  "while", "yield", "elif",
]);

export function escapeHtml(value: string): string {
  return String(value ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

/** Return the URL only when it is an absolute http(s) URL, else null. */
function safeUrl(raw: string): string | null {
  const cleaned = raw.trim().replace(/[\u0000-\u0020\u007f]+/g, "");
  if (!cleaned) return null;
  try {
    const url = new URL(cleaned);
    return url.protocol === "http:" || url.protocol === "https:" ? cleaned : null;
  } catch {
    return null;
  }
}

function isAlnum(ch: string | undefined): boolean {
  return ch !== undefined && /[A-Za-z0-9]/.test(ch);
}

function parseLinkDest(raw: string): { url: string; title: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { url: "", title: null };
  const readTitle = (rest: string): string | null => {
    const match = /^(?:"([^"]*)"|'([^']*)'|\(([^)]*)\))$/.exec(rest.trim());
    return match ? (match[1] ?? match[2] ?? match[3] ?? null) : null;
  };
  if (trimmed.startsWith("<")) {
    const gt = trimmed.indexOf(">");
    if (gt >= 0) {
      return { url: trimmed.slice(1, gt), title: readTitle(trimmed.slice(gt + 1)) };
    }
  }
  const splitAt = trimmed.search(/\s/);
  if (splitAt < 0) return { url: trimmed, title: null };
  return { url: trimmed.slice(0, splitAt), title: readTitle(trimmed.slice(splitAt + 1)) };
}

function findClosingBracket(text: string, openIdx: number): number {
  let depth = 0;
  let inCode = false;
  for (let i = openIdx; i < text.length; i += 1) {
    const ch = text[i];
    if (ch === "\\") {
      i += 1;
      continue;
    }
    if (ch === "`") {
      inCode = !inCode;
      continue;
    }
    if (inCode) continue;
    if (ch === "[") depth += 1;
    else if (ch === "]") {
      depth -= 1;
      if (depth === 0) return i;
    }
  }
  return -1;
}

function findClosingParen(text: string, openIdx: number): number {
  let depth = 0;
  let inAngle = false;
  let inDouble = false;
  let inSingle = false;
  for (let i = openIdx; i < text.length; i += 1) {
    const ch = text[i];
    if (ch === "\\") {
      i += 1;
      continue;
    }
    if (inAngle) {
      if (ch === ">") inAngle = false;
      continue;
    }
    if (inDouble) {
      if (ch === '"') inDouble = false;
      continue;
    }
    if (inSingle) {
      if (ch === "'") inSingle = false;
      continue;
    }
    if (ch === "<" && depth >= 1) {
      inAngle = true;
      continue;
    }
    if (ch === '"' && (i === openIdx + 1 || /\s/.test(text[i - 1]))) {
      inDouble = true;
      continue;
    }
    if (ch === "'" && (i === openIdx + 1 || /\s/.test(text[i - 1]))) {
      inSingle = true;
      continue;
    }
    if (ch === "(") depth += 1;
    else if (ch === ")") {
      depth -= 1;
      if (depth === 0) return i;
    }
  }
  return -1;
}

/** Find a single-marker emphasis closer that is not part of a double marker. */
function findEmphasisClose(text: string, start: number, marker: string): number {
  for (let i = start; i < text.length; i += 1) {
    if (text[i] !== marker) continue;
    if (text[i + 1] === marker || text[i - 1] === marker) continue;
    if (text[i - 1] === " " || text[i - 1] === "\n") continue;
    if (marker === "_" && isAlnum(text[i + 1])) continue;
    return i;
  }
  return -1;
}

export function inlineMarkdown(value: string): string {
  const text = String(value ?? "");
  let html = "";
  let i = 0;

  const linkAttrs = (title: string | null): string =>
    `${title ? ` title="${escapeHtml(title)}"` : ""} target="_blank" rel="noopener noreferrer"`;

  while (i < text.length) {
    const ch = text[i];

    // Backslash escape of punctuation renders the punctuation literally.
    if (ch === "\\" && i + 1 < text.length && /[!-/:-@[-`{-~]/.test(text[i + 1])) {
      html += escapeHtml(text[i + 1]);
      i += 2;
      continue;
    }

    // Inline code span (equal-length backtick run).
    if (ch === "`") {
      let run = 1;
      while (text[i + run] === "`") run += 1;
      const ticks = "`".repeat(run);
      let close = -1;
      let search = i + run;
      for (;;) {
        const idx = text.indexOf(ticks, search);
        if (idx < 0) break;
        if (text[idx + run] !== "`") {
          close = idx;
          break;
        }
        search = idx + 1;
      }
      if (close >= 0) {
        let code = text.slice(i + run, close).replace(/\n/g, " ");
        if (code.length >= 2 && code.startsWith(" ") && code.endsWith(" ") && code.trim()) {
          code = code.slice(1, -1);
        }
        html += `<code>${escapeHtml(code)}</code>`;
        i = close + run;
      } else {
        html += escapeHtml(ticks);
        i += run;
      }
      continue;
    }

    // Links and images: [text](url "title") / ![alt](url)
    const isImage = ch === "!" && text[i + 1] === "[";
    if (isImage || ch === "[") {
      const bracketStart = isImage ? i + 1 : i;
      const bracketClose = findClosingBracket(text, bracketStart);
      if (bracketClose > bracketStart && text[bracketClose + 1] === "(") {
        const parenClose = findClosingParen(text, bracketClose + 1);
        if (parenClose > bracketClose + 1) {
          const label = text.slice(bracketStart + 1, bracketClose);
          const dest = parseLinkDest(text.slice(bracketClose + 2, parenClose));
          const safe = safeUrl(dest.url);
          if (isImage) {
            html += safe
              ? `<img class="message-inline-image" data-image-preview="1" src="${escapeHtml(safe)}" alt="${escapeHtml(label)}"${dest.title ? ` title="${escapeHtml(dest.title)}"` : ""} loading="lazy" referrerpolicy="no-referrer">`
              : escapeHtml(label);
          } else {
            const inner = inlineMarkdown(label);
            html += safe
              ? `<a href="${escapeHtml(safe)}"${linkAttrs(dest.title)}>${inner}</a>`
              : inner;
          }
          i = parenClose + 1;
          continue;
        }
      }
    }

    // Angle autolinks: <https://example.com>
    if (ch === "<") {
      const match = /^<(https?:\/\/[^>\s]+)>/i.exec(text.slice(i));
      if (match) {
        const safe = safeUrl(match[1]);
        if (safe) {
          html += `<a href="${escapeHtml(safe)}"${linkAttrs(null)}>${escapeHtml(safe)}</a>`;
          i += match[0].length;
          continue;
        }
      }
    }

    // Strikethrough, then strong+emphasis, strong, emphasis.
    if (text.startsWith("~~", i) && text[i + 2] && text[i + 2] !== " ") {
      const close = text.indexOf("~~", i + 2);
      if (close > i + 2 && text[close - 1] !== " ") {
        html += `<del>${inlineMarkdown(text.slice(i + 2, close))}</del>`;
        i = close + 2;
        continue;
      }
    }
    const triple = text.startsWith("***", i) ? "***" : text.startsWith("___", i) ? "___" : null;
    if (triple && !(triple === "___" && isAlnum(text[i - 1]))) {
      const close = text.indexOf(triple, i + 3);
      if (close > i + 3) {
        html += `<strong><em>${inlineMarkdown(text.slice(i + 3, close))}</em></strong>`;
        i = close + 3;
        continue;
      }
    }
    const strong = text.startsWith("**", i) ? "**" : text.startsWith("__", i) ? "__" : null;
    if (strong && text[i + 2] && text[i + 2] !== " " && !(strong === "__" && isAlnum(text[i - 1]))) {
      const close = text.indexOf(strong, i + 2);
      if (close > i + 2 && text[close - 1] !== " " && !(strong === "__" && isAlnum(text[close + 2]))) {
        html += `<strong>${inlineMarkdown(text.slice(i + 2, close))}</strong>`;
        i = close + 2;
        continue;
      }
    }
    if (ch === "*" && text[i + 1] && text[i + 1] !== " " && text[i + 1] !== "*") {
      const close = findEmphasisClose(text, i + 1, "*");
      if (close > i + 1) {
        html += `<em>${inlineMarkdown(text.slice(i + 1, close))}</em>`;
        i = close + 1;
        continue;
      }
    }
    if (ch === "_" && text[i + 1] && text[i + 1] !== " " && text[i + 1] !== "_" && !isAlnum(text[i - 1])) {
      const close = findEmphasisClose(text, i + 1, "_");
      if (close > i + 1) {
        html += `<em>${inlineMarkdown(text.slice(i + 1, close))}</em>`;
        i = close + 1;
        continue;
      }
    }

    // Bare autolink literals for http(s) URLs at a word boundary (GFM).
    if (
      (text.startsWith("https://", i) || text.startsWith("http://", i)) &&
      (i === 0 || /[\s(\[{"']/.test(text[i - 1]))
    ) {
      let end = i;
      while (end < text.length && !/[\s<]/.test(text[end])) end += 1;
      let url = text.slice(i, end);
      let trailing = "";
      const count = (needle: string) => url.split(needle).length - 1;
      while (url.endsWith(")") && count(")") > count("(")) {
        trailing = `)${trailing}`;
        url = url.slice(0, -1);
      }
      while (/[.,;:!?]$/.test(url)) {
        trailing = `${url.slice(-1)}${trailing}`;
        url = url.slice(0, -1);
      }
      const safe = safeUrl(url);
      if (safe) {
        html += `<a href="${escapeHtml(safe)}"${linkAttrs(null)}>${escapeHtml(safe)}</a>${escapeHtml(trailing)}`;
        i = end;
        continue;
      }
    }

    // Plain text run up to the next potential markup opener.
    let j = i + 1;
    while (j < text.length) {
      const next = text[j];
      if ("`![<\\*~_".includes(next)) break;
      if (next === "h" && (text.startsWith("https://", j) || text.startsWith("http://", j))) break;
      j += 1;
    }
    html += escapeHtml(text.slice(i, j));
    i = j;
  }
  return html;
}

/** Lightweight, XSS-safe syntax highlighting (text content is preserved). */
function highlightCode(code: string): string {
  const pattern =
    /(<!--[\s\S]*?-->|\/\*[\s\S]*?\*\/|\/\/[^\n]*|^[ \t]*#[^\n]*|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`|\b\d[\d_]*(?:\.\d+)?(?:[eE][+-]?\d+)?\b|\b[A-Za-z_$][\w$]*\b)/gm;
  let html = "";
  let last = 0;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(code)) !== null) {
    html += escapeHtml(code.slice(last, match.index));
    const token = match[0];
    let cls = "";
    if (
      token.startsWith("<!--") || token.startsWith("/*") || token.startsWith("//") || token.trimStart().startsWith("#")
    ) {
      cls = "tok-com";
    } else if (token.startsWith('"') || token.startsWith("'") || token.startsWith("`")) {
      cls = "tok-str";
    } else if (/^\d/.test(token)) {
      cls = "tok-num";
    } else if (KEYWORDS.has(token)) {
      cls = "tok-kw";
    }
    html += cls ? `<span class="${cls}">${escapeHtml(token)}</span>` : escapeHtml(token);
    last = match.index + token.length;
    if (token.length === 0) pattern.lastIndex += 1;
  }
  html += escapeHtml(code.slice(last));
  return html;
}

function renderCodeBlock(info: string, code: string): string {
  const rawLang = info.trim().split(/\s+/)[0] ?? "";
  const lang = /^[A-Za-z0-9_+.-]+$/.test(rawLang) ? rawLang : "";
  const displayLang = lang || "text";
  const artifactKind = ARTIFACT_KINDS[lang.toLowerCase()] ?? null;
  const preview = artifactKind
    ? `<button type="button" class="code-preview-btn" data-open-artifact-lang="${escapeHtml(artifactKind)}" data-open-artifact-code="${escapeHtml(code)}">Preview</button>`
    : "";
  return `<div class="code-block"><div class="code-head"><span class="code-lang">${escapeHtml(displayLang)}</span><span class="code-actions">${preview}<button type="button" class="code-copy" data-copy-code="${escapeHtml(code)}">Copy</button></span></div><pre class="code-pre"><code${lang ? ` class="language-${escapeHtml(lang.toLowerCase())}"` : ""}>${highlightCode(code)}</code></pre></div>`;
}

type Alignment = "left" | "center" | "right" | null;

function splitTableRow(line: string): string[] {
  let text = line.trim();
  if (text.startsWith("|")) text = text.slice(1);
  if (text.endsWith("|") && !text.endsWith("\\|")) text = text.slice(0, -1);
  const cells: string[] = [];
  let current = "";
  let inCode = false;
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];
    if (ch === "\\" && text[i + 1] === "|") {
      current += "|";
      i += 1;
      continue;
    }
    if (ch === "`") {
      inCode = !inCode;
      current += ch;
      continue;
    }
    if (ch === "|" && !inCode) {
      cells.push(current.trim());
      current = "";
      continue;
    }
    current += ch;
  }
  cells.push(current.trim());
  return cells;
}

function parseDelimiterRow(line: string, expected: number): Alignment[] | null {
  if (!line.includes("-")) return null;
  const cells = splitTableRow(line);
  if (cells.length !== expected) return null;
  const aligns: Alignment[] = [];
  for (const cell of cells) {
    if (!/^:?-{1,}:?$/.test(cell)) return null;
    aligns.push(cell.startsWith(":") && cell.endsWith(":") ? "center" : cell.endsWith(":") ? "right" : cell.startsWith(":") ? "left" : null);
  }
  return aligns;
}

function readTable(lines: string[], start: number): { html: string; next: number } | null {
  if (start + 1 >= lines.length || !lines[start].includes("|")) return null;
  const header = splitTableRow(lines[start]);
  if (header.length === 0) return null;
  const aligns = parseDelimiterRow(lines[start + 1], header.length);
  if (!aligns) return null;

  const alignAttrs = (align: Alignment): string =>
    align ? ` style="text-align:${align}" align="${align}"` : "";
  const headHtml = header
    .map((cell, idx) => `<th${alignAttrs(aligns[idx])}>${inlineMarkdown(cell)}</th>`)
    .join("");

  let bodyHtml = "";
  let i = start + 2;
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim() || !line.includes("|")) break;
    if (/^\s{0,3}(`{3,}|~{3,})/.test(line) || /^\s{0,3}#{1,6}\s/.test(line) || /^\s{0,3}>/.test(line)) break;
    const cells = splitTableRow(line);
    while (cells.length < header.length) cells.push("");
    bodyHtml += `<tr>${cells
      .slice(0, header.length)
      .map((cell, idx) => `<td${alignAttrs(aligns[idx])}>${inlineMarkdown(cell)}</td>`)
      .join("")}</tr>`;
    i += 1;
  }
  return {
    html: `<div class="md-table-wrap"><table class="md-table"><thead><tr>${headHtml}</tr></thead><tbody>${bodyHtml}</tbody></table></div>`,
    next: i,
  };
}

interface ListItemMatch {
  indent: number;
  ordered: boolean;
  start: number;
  checked: boolean | null;
  content: string;
}

function indentOf(line: string): number {
  const leading = (/^[ \t]*/.exec(line)?.[0] ?? "").replace(/\t/g, "    ");
  return leading.length;
}

function matchListItem(line: string): ListItemMatch | null {
  const match = /^(\s*)([-*+]|\d+[.)])(?:\s+(.*)|\s*)$/.exec(line);
  if (!match) return null;
  const ordered = /^\d/.test(match[2]);
  let content = match[3] ?? "";
  let checked: boolean | null = null;
  if (!ordered) {
    const task = /^\[( |x|X)\]\s+(.*)$/.exec(content);
    if (task) {
      checked = (task[1] ?? "").toLowerCase() === "x";
      content = task[2] ?? "";
    }
  }
  return {
    indent: (match[1] ?? "").replace(/\t/g, "    ").length,
    ordered,
    start: ordered ? Number.parseInt(match[2], 10) : 1,
    checked,
    content,
  };
}

function renderListBlock(rawLines: string[]): string {
  const first = matchListItem(rawLines[0]);
  if (!first) return "";
  interface Item {
    checked: boolean | null;
    text: string;
    sublines: string[];
  }
  const items: Item[] = [];
  for (const line of rawLines) {
    const item = matchListItem(line);
    if (item && item.indent <= first.indent + 1 && item.ordered === first.ordered) {
      items.push({ checked: item.checked, text: item.content, sublines: [] });
    } else if (items.length > 0) {
      items[items.length - 1].sublines.push(line);
    }
  }
  const tag = first.ordered ? "ol" : "ul";
  const startAttr = first.ordered && first.start !== 1 ? ` start="${first.start}"` : "";
  const itemsHtml = items
    .map((item) => {
      let inner = item.checked !== null
        ? `<input class="task-checkbox" type="checkbox" disabled${item.checked ? " checked" : ""}> `
        : "";
      inner += inlineMarkdown(item.text);
      const subText = item.sublines.join("\n");
      if (subText.trim()) inner += renderMarkdown(subText);
      return `<li${item.checked !== null ? ' class="task-item"' : ""}>${inner}</li>`;
    })
    .join("");
  return `<${tag}${startAttr}>${itemsHtml}</${tag}>`;
}

const FENCE_RE = /^\s{0,3}(`{3,}|~{3,})\s*([^`\s~]*)\s*(.*)$/;
const HEADING_RE = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/;
const HR_RE = /^\s{0,3}((?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$/;
const SETEXT_RE = /^\s{0,3}(=+|-+)\s*$/;
const BLOCKQUOTE_RE = /^\s{0,3}>\s?(.*)$/;

export function renderMarkdown(value: string): string {
  const lines = String(value ?? "").replace(/\r\n?/g, "\n").split("\n");
  let html = "";
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (!line.trim()) {
      i += 1;
      continue;
    }

    // Fenced code block.
    const fence = FENCE_RE.exec(line);
    if (fence) {
      const marker = fence[1][0];
      const closeRe = new RegExp(`^\\s{0,3}[${marker}]{${fence[1].length},}\\s*$`);
      const body: string[] = [];
      i += 1;
      while (i < lines.length && !closeRe.test(lines[i])) {
        body.push(lines[i]);
        i += 1;
      }
      if (i < lines.length) i += 1;
      html += renderCodeBlock(fence[2] ?? "", body.join("\n"));
      continue;
    }

    // ATX heading.
    const heading = HEADING_RE.exec(line);
    if (heading) {
      const level = heading[1].length;
      html += `<h${level}>${inlineMarkdown(heading[2] ?? "")}</h${level}>`;
      i += 1;
      continue;
    }

    // Thematic break.
    if (HR_RE.test(line)) {
      html += "<hr>";
      i += 1;
      continue;
    }

    // Blockquote (recursive so nested quotes and inner blocks just work).
    if (BLOCKQUOTE_RE.test(line)) {
      const inner: string[] = [];
      while (i < lines.length) {
        const quote = BLOCKQUOTE_RE.exec(lines[i]);
        if (!quote) break;
        inner.push(quote[1] ?? "");
        i += 1;
      }
      html += `<blockquote>${renderMarkdown(inner.join("\n"))}</blockquote>`;
      continue;
    }

    // GFM table.
    const table = readTable(lines, i);
    if (table) {
      html += table.html;
      i = table.next;
      continue;
    }

    // List (flat, task and simply-nested items).
    if (matchListItem(line)) {
      const raw: string[] = [];
      while (i < lines.length) {
        const current = lines[i];
        if (matchListItem(current)) {
          raw.push(current);
          i += 1;
          continue;
        }
        if (!current.trim()) {
          let j = i + 1;
          while (j < lines.length && !lines[j].trim()) j += 1;
          if (j < lines.length && (matchListItem(lines[j]) || indentOf(lines[j]) >= 2)) {
            raw.push(current);
            i += 1;
            continue;
          }
          break;
        }
        if (indentOf(current) >= 2) {
          raw.push(current);
          i += 1;
          continue;
        }
        break;
      }
      html += renderListBlock(raw);
      continue;
    }

    // Indented code block (only reachable at a fresh block boundary).
    if (/^(?: {4}|\t)/.test(line)) {
      const body: string[] = [];
      while (i < lines.length && (/^(?: {4}|\t)/.test(lines[i]) || !lines[i].trim())) {
        body.push(lines[i].trim() ? lines[i].replace(/^(?: {4}|\t)/, "") : "");
        i += 1;
      }
      while (body.length > 0 && !body[body.length - 1].trim()) body.pop();
      html += renderCodeBlock("", body.join("\n"));
      continue;
    }

    // Paragraph, honoring setext headings and block interruptions.
    const paragraph: string[] = [line];
    i += 1;
    let setextLevel = 0;
    while (i < lines.length) {
      const next = lines[i];
      if (!next.trim()) break;
      const setext = SETEXT_RE.exec(next);
      if (setext) {
        setextLevel = (setext[1][0] === "=" ? 1 : 2);
        i += 1;
        break;
      }
      if (FENCE_RE.test(next) || HEADING_RE.test(next) || HR_RE.test(next) || BLOCKQUOTE_RE.test(next)) break;
      if (readTable(lines, i)) break;
      const item = matchListItem(next);
      if (item && (!item.ordered || item.start === 1) && item.content.trim()) break;
      paragraph.push(next);
      i += 1;
    }
    const body = inlineMarkdown(paragraph.join("\n"));
    html += setextLevel ? `<h${setextLevel}>${body}</h${setextLevel}>` : `<p>${body}</p>`;
  }
  return html;
}
