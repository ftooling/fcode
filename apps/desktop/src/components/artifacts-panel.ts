// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Design-artifact drawer.
//!
//! Extracts fenced design artifacts (HTML/SVG/Mermaid/multi-section markdown)
//! from assistant messages, merges revisions into `state.artifacts`, and
//! renders an isolated preview. The iframe sandbox allows scripts only (never
//! `allow-same-origin`), and Mermaid is rendered locally to SVG with no
//! external CDN requests.

import { t } from "../i18n";
import { escapeHtml } from "../lib/format";
import { state } from "../state/store";
import type { ArtifactEntry } from "../state/types";

type ViewMode = "preview" | "source";
type Viewport = "desktop" | "tablet" | "mobile";

const FENCE = /^\s*```\s*([^\s`]*)\s*(.*)$/;
const CLOSE = /^\s*```\s*$/;
const HEADING = /^\s*#{1,6}\s+(.*)$/;

/** Locked-down CSP injected into every srcdoc document. */
const CSP =
  "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:";

let viewMode: ViewMode = "preview";
let viewport: Viewport = "desktop";

function slug(value: string): string {
  return (
    value
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "") || "artifact"
  );
}

function kindFor(lang: string): ArtifactEntry["kind"] | null {
  const value = lang.toLowerCase();
  if (value === "html" || value === "htm") return "html";
  if (value === "svg") return "svg";
  if (value === "mermaid" || value === "mmd") return "mermaid";
  if (value === "markdown" || value === "md") return "markdown";
  return null;
}

function parseVersion(value: string): number | null {
  const match = /v(\d+)/i.exec(value);
  if (!match) return null;
  const version = Number(match[1]);
  return Number.isFinite(version) && version > 0 ? version : null;
}

function cleanLabel(value: string): string {
  return value
    .replace(/\bv\d+\b/gi, "")
    .replace(/^[\s\-–\u2014:|]+|[\s\-–\u2014:|]+$/g, "")
    .trim();
}

/**
 * Extract fenced design artifacts from assistant markdown and merge their
 * versions into `state.artifacts`. Re-extracting an identical `id`+`version`
 * replaces the previous entry instead of duplicating it. Returns the entries
 * produced from this text only.
 */
export function extractArtifactsFromMarkdown(text: string): ArtifactEntry[] {
  const lines = String(text ?? "").split(/\r?\n/);
  const extracted: ArtifactEntry[] = [];
  let heading = "";
  let i = 0;

  while (i < lines.length) {
    const fence = FENCE.exec(lines[i]);
    if (!fence) {
      const headingMatch = HEADING.exec(lines[i]);
      if (headingMatch) heading = headingMatch[1] ?? "";
      i += 1;
      continue;
    }

    const lang = fence[1] ?? "";
    const info = (fence[2] ?? "").trim();
    const kind = kindFor(lang);
    const body: string[] = [];
    i += 1;
    while (i < lines.length && !CLOSE.test(lines[i])) {
      body.push(lines[i]);
      i += 1;
    }
    if (i < lines.length) i += 1; // consume closing fence

    if (!kind) continue;
    const content = body.join("\n").trim();
    if (!content) continue;

    if (kind === "markdown") {
      const sections = body.filter((line) => HEADING.test(line)).length;
      const isSpec = /design\s*spec|specification|layout\s*spec/i.test(content);
      if (sections < 2 && !isSpec) continue;
    }

    const version = parseVersion(info) ?? parseVersion(heading) ?? 1;
    const title = cleanLabel(info) || cleanLabel(heading) || `${kind} design`;
    extracted.push({
      id: `${kind}-${slug(title)}`,
      title,
      kind,
      language: lang || undefined,
      content,
      version,
      createdAt: Date.now(),
    });
  }

  mergeArtifacts(extracted);
  return extracted;
}

function mergeArtifacts(entries: ArtifactEntry[]): void {
  if (entries.length === 0) return;
  for (const entry of entries) {
    const index = state.artifacts.findIndex(
      (item) => item.id === entry.id && item.version === entry.version,
    );
    if (index >= 0) state.artifacts[index] = entry;
    else state.artifacts.push(entry);
  }
  state.artifacts.sort((a, b) => a.id.localeCompare(b.id) || a.version - b.version);
  if (!state.artifacts.some((item) => item.id === state.activeArtifactId)) {
    state.activeArtifactId = state.artifacts[0]?.id ?? null;
  }
}

function inlineMarkup(value: string): string {
  return escapeHtml(value)
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
}

/** Minimal local markdown renderer for multi-section design specs. */
function renderMarkdownLite(content: string): string {
  const lines = content.split(/\r?\n/);
  let html = "";
  let inList = false;
  const closeList = () => {
    if (inList) {
      html += "</ul>";
      inList = false;
    }
  };
  for (const raw of lines) {
    const line = raw.trimEnd();
    if (!line.trim()) {
      closeList();
      continue;
    }
    const heading = /^(#{1,6})\s+(.*)$/.exec(line);
    if (heading) {
      closeList();
      const level = Math.min(heading[1].length, 4);
      html += `<h${level}>${inlineMarkup(heading[2] ?? "")}</h${level}>`;
      continue;
    }
    const bullet = /^\s*[-*]\s+(.*)$/.exec(line);
    if (bullet) {
      if (!inList) {
        html += "<ul>";
        inList = true;
      }
      html += `<li>${inlineMarkup(bullet[1] ?? "")}</li>`;
      continue;
    }
    closeList();
    html += `<p>${inlineMarkup(line)}</p>`;
  }
  closeList();
  return html;
}

interface FlowNode {
  id: string;
  label: string;
}
interface FlowEdge {
  from: string;
  to: string;
}

/** Dependency-free Mermaid flowchart → clean SVG (no CDN, no remote fetch). */
function renderMermaid(content: string): string {
  const lines = content
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line && !line.startsWith("%%"));
  const header = lines.shift() ?? "";
  const direction = /\b(TD|TB|BT|RL|LR)\b/i.exec(header)?.[1]?.toUpperCase() ?? "TD";
  const horizontal = direction === "LR" || direction === "RL";

  const nodes: FlowNode[] = [];
  const edges: FlowEdge[] = [];
  const parseNode = (token: string): FlowNode => {
    const value = token.trim();
    const match = /^([\w.-]+)\s*(?:\[([^\]]*)\]|\{([^}]*)\}|\(([^)]*)\))?$/.exec(value);
    if (!match) {
      return { id: value.replace(/[^a-z0-9_-]/gi, "_"), label: value };
    }
    const label = match[2] ?? match[3] ?? match[4] ?? match[1] ?? value;
    return { id: match[1] ?? value, label: label.trim() };
  };
  const addNode = (node: FlowNode) => {
    if (!nodes.some((item) => item.id === node.id)) nodes.push(node);
  };

  for (const line of lines) {
    if (/^(graph|flowchart)\b/i.test(line)) continue;
    const parts = line
      .split(/\s*(?:-->|==>|-\.->|---)\s*/)
      .map((part) => part.trim())
      .filter(Boolean);
    if (parts.length === 0) continue;
    const parsed = parts.map(parseNode);
    parsed.forEach(addNode);
    for (let index = 0; index < parsed.length - 1; index += 1) {
      edges.push({ from: parsed[index].id, to: parsed[index + 1].id });
    }
  }

  if (nodes.length === 0) {
    return `<pre style="white-space:pre-wrap;color:#98a0ae;font:12px var(--mono, monospace)">${escapeHtml(content)}</pre>`;
  }

  const width = 180;
  const height = 46;
  const gap = 30;
  const pad = 24;
  const canvasWidth = horizontal
    ? pad * 2 + nodes.length * width + (nodes.length - 1) * gap
    : pad * 2 + width;
  const canvasHeight = horizontal
    ? pad * 2 + height
    : pad * 2 + nodes.length * height + (nodes.length - 1) * gap;
  const positions = new Map<string, { x: number; y: number }>();
  nodes.forEach((node, index) => {
    positions.set(node.id, {
      x: horizontal ? pad + index * (width + gap) : pad,
      y: horizontal ? pad : pad + index * (height + gap),
    });
  });

  let shapes = "";
  for (const node of nodes) {
    const point = positions.get(node.id);
    if (!point) continue;
    shapes += `<rect x="${point.x}" y="${point.y}" width="${width}" height="${height}" rx="8" fill="#22252b" stroke="#5cc8c2" stroke-width="1.5"/>`;
    shapes += `<text x="${point.x + width / 2}" y="${point.y + height / 2 + 4}" text-anchor="middle" font-family="sans-serif" font-size="12" fill="#eceef2">${escapeHtml(node.label)}</text>`;
  }
  for (const edge of edges) {
    const from = positions.get(edge.from);
    const to = positions.get(edge.to);
    if (!from || !to) continue;
    const x1 = horizontal ? from.x + width : from.x + width / 2;
    const y1 = horizontal ? from.y + height / 2 : from.y + height;
    const x2 = horizontal ? to.x - 6 : to.x + width / 2;
    const y2 = horizontal ? to.y + height / 2 : to.y - 6;
    shapes += `<line x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}" stroke="#98a0ae" stroke-width="1.5" marker-end="url(#artifact-arrow)"/>`;
  }

  return `<div style="padding:16px"><svg xmlns="http://www.w3.org/2000/svg" width="${canvasWidth}" height="${canvasHeight}" viewBox="0 0 ${canvasWidth} ${canvasHeight}"><defs><marker id="artifact-arrow" markerWidth="8" markerHeight="8" refX="6" refY="3" orient="auto"><path d="M0,0 L6,3 L0,6 Z" fill="#98a0ae"/></marker></defs>${shapes}</svg></div>`;
}

/** Build a fully isolated srcdoc document for the given artifact + mode. */
function documentFor(artifact: ArtifactEntry | null, mode: ViewMode): string {
  const head = `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${CSP}"><style>html,body{margin:0;min-height:100%;background:#0e0f11;color:#eceef2;font:13px/1.55 sans-serif}h1,h2,h3{margin:12px 0 6px}ul{padding-left:20px}code{font-family:monospace;background:#22252b;padding:1px 4px;border-radius:4px}pre{margin:0;padding:14px;white-space:pre-wrap;overflow-wrap:anywhere;color:#eceef2;font:12px/1.5 monospace}svg{max-width:100%;height:auto}</style></head><body>`;
  if (!artifact) {
    return `${head}<p style="padding:14px;color:#98a0ae">No artifact selected.</p></body></html>`;
  }
  let body: string;
  if (mode === "source") {
    body = `<pre>${escapeHtml(artifact.content)}</pre>`;
  } else {
    switch (artifact.kind) {
      case "html":
      case "svg":
        body = artifact.content;
        break;
      case "mermaid":
        body = renderMermaid(artifact.content);
        break;
      case "markdown":
        body = `<div style="padding:12px 18px">${renderMarkdownLite(artifact.content)}</div>`;
        break;
      default:
        body = `<pre>${escapeHtml(artifact.content)}</pre>`;
    }
  }
  return `${head}${body}</body></html>`;
}

function selectedArtifact(): ArtifactEntry | null {
  return (
    state.artifacts.find((item) => item.id === state.activeArtifactId) ??
    state.artifacts[0] ??
    null
  );
}

function versionOptions(): string {
  return state.artifacts
    .map(
      (item) =>
        `<option value="${escapeHtml(item.id)}"${item.id === state.activeArtifactId ? " selected" : ""}>${escapeHtml(item.title)} · v${item.version}</option>`,
    )
    .join("");
}

export function renderArtifactsPanel(
  _onClose: () => void,
  _onNotify: (msg: string) => void,
): string {
  const empty = state.artifacts.length === 0;
  const frame = empty
    ? `<div class="artifact-empty">No artifacts yet. Ask fcode for a design spec and it will appear here.</div>`
    : `<div class="artifact-stage" data-artifact-stage><iframe class="artifact-frame${viewport === "tablet" ? " viewport-tablet" : viewport === "mobile" ? " viewport-mobile" : ""}" sandbox="allow-scripts" referrerpolicy="no-referrer" title="Artifact preview" srcdoc="${escapeHtml(documentFor(selectedArtifact(), viewMode))}"></iframe></div>`;

  return `<aside class="artifacts-drawer" role="dialog" aria-label="Design artifacts">
    <div class="artifacts-drawer-header">
      <div class="artifacts-heading"><strong>Artifacts</strong><span class="artifacts-count">${state.artifacts.length}</span></div>
      <select class="artifact-select" data-artifact-select aria-label="Artifact version"${empty ? " disabled" : ""}>${versionOptions()}</select>
      <div class="artifact-toolbar">
        <div class="artifact-segment" role="group" aria-label="View mode">
          <button type="button" class="artifact-chip${viewMode === "preview" ? " active" : ""}" data-artifact-mode="preview">Preview</button>
          <button type="button" class="artifact-chip${viewMode === "source" ? " active" : ""}" data-artifact-mode="source">Source</button>
        </div>
        <div class="artifact-segment" role="group" aria-label="Viewport">
          <button type="button" class="artifact-chip${viewport === "desktop" ? " active" : ""}" data-artifact-viewport="desktop">Desktop</button>
          <button type="button" class="artifact-chip${viewport === "tablet" ? " active" : ""}" data-artifact-viewport="tablet">Tablet</button>
          <button type="button" class="artifact-chip${viewport === "mobile" ? " active" : ""}" data-artifact-viewport="mobile">Mobile</button>
        </div>
        <button type="button" class="ghost-button small" data-artifact-copy${empty ? " disabled" : ""}>${escapeHtml(t("terminal.copy"))}</button>
        <button type="button" class="primary-button small" data-artifact-save${empty ? " disabled" : ""}>${escapeHtml(t("common.save"))}</button>
        <button type="button" class="ghost-button small" data-artifact-close>${escapeHtml(t("common.close"))}</button>
      </div>
    </div>
    ${frame}
  </aside>`;
}

function extensionFor(artifact: ArtifactEntry): string {
  if (artifact.kind === "html") return "html";
  if (artifact.kind === "svg") return "svg";
  return "md";
}

function mimeFor(artifact: ArtifactEntry): string {
  if (artifact.kind === "html") return "text/html";
  if (artifact.kind === "svg") return "image/svg+xml";
  return "text/markdown";
}

export function bindArtifactsPanelEvents(
  root: HTMLElement,
  onClose: () => void,
  onNotify: (msg: string) => void,
): void {
  const drawer = root.querySelector<HTMLElement>(".artifacts-drawer") ?? root;
  const frame = drawer.querySelector<HTMLIFrameElement>(".artifact-frame");
  const select = drawer.querySelector<HTMLSelectElement>("[data-artifact-select]");

  const refresh = () => {
    const artifact = selectedArtifact();
    if (!artifact || !frame) return;
    frame.srcdoc = documentFor(artifact, viewMode);
    frame.classList.toggle("viewport-tablet", viewport === "tablet");
    frame.classList.toggle("viewport-mobile", viewport === "mobile");
  };

  select?.addEventListener("change", () => {
    state.activeArtifactId = select.value || null;
    refresh();
  });

  drawer.querySelectorAll<HTMLElement>("[data-artifact-mode]").forEach((button) => {
    button.addEventListener("click", () => {
      viewMode = button.dataset.artifactMode === "source" ? "source" : "preview";
      drawer.querySelectorAll<HTMLElement>("[data-artifact-mode]").forEach((item) => {
        item.classList.toggle("active", item === button);
      });
      refresh();
    });
  });

  drawer.querySelectorAll<HTMLElement>("[data-artifact-viewport]").forEach((button) => {
    button.addEventListener("click", () => {
      const requested = button.dataset.artifactViewport;
      viewport = requested === "tablet" || requested === "mobile" ? requested : "desktop";
      drawer.querySelectorAll<HTMLElement>("[data-artifact-viewport]").forEach((item) => {
        item.classList.toggle("active", item === button);
      });
      refresh();
    });
  });

  drawer.querySelector<HTMLElement>("[data-artifact-copy]")?.addEventListener("click", () => {
    const artifact = selectedArtifact();
    if (!artifact) return;
    void navigator.clipboard
      .writeText(artifact.content)
      .then(() => onNotify("Artifact source copied to clipboard"))
      .catch(() => onNotify("Clipboard is unavailable in this context"));
  });

  drawer.querySelector<HTMLElement>("[data-artifact-save]")?.addEventListener("click", () => {
    const artifact = selectedArtifact();
    if (!artifact) return;
    const blob = new Blob([artifact.content], { type: mimeFor(artifact) });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = `${artifact.id}-v${artifact.version}.${extensionFor(artifact)}`;
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
    URL.revokeObjectURL(url);
    onNotify(`Saved ${artifact.title} v${artifact.version}`);
  });

  drawer.querySelector<HTMLElement>("[data-artifact-close]")?.addEventListener("click", () => {
    state.artifactsOpen = false;
    onClose();
  });
}
