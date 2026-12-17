// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! 1-click AI config importer dialog.
//!
//! Scans for supported external tool configs, previews a secret-masked
//! migration diff, and applies only after explicit confirmation. The daemon
//! replaces discovered secrets with `${IMPORT_SECRET_N}` placeholders before
//! any payload leaves the process; this view highlights those tokens.

import { apiGet, apiPost } from "../api/client";
import { t } from "../i18n";
import { escapeHtml, type Json } from "../lib/format";
import { pushManagedOverlay } from "../ui/overlay";

interface ScanSource {
  source: string;
  found: boolean;
  paths: string[];
}
interface ScanResult {
  sources: ScanSource[];
}
interface PreviewResult {
  sources: string[];
  providers: Json[];
  mcp_servers: Json[];
  default_model?: string | null;
  diff: string;
  warnings: string[];
  conflicts: string[];
}
interface ApplyResult {
  providers_added: number;
  providers_updated: number;
  mcp_servers_added: number;
  default_model_set: boolean;
  warnings: string[];
}

const SECRET_TOKEN = /\$\{IMPORT_SECRET_\d+\}/g;
const SOURCE_LABELS: Record<string, string> = {
  claude: "Claude Code",
  codex: "Codex",
  opencode: "OpenCode",
};

function highlightSecrets(diff: string): string {
  return escapeHtml(diff).replace(
    SECRET_TOKEN,
    (token) => `<span class="secret-mask">${token}</span>`,
  );
}

function overlayMarkup(): string {
  return `<div class="onboarding-card">
    <header class="onboarding-header">
      <div class="onboarding-brand">fcode</div>
      <h2>1-Click AI Config Import</h2>
      <p>Detect Claude Code, Codex, or OpenCode configs. Secrets are masked as ${"${IMPORT_SECRET_N}"} before preview and never leave this machine unmasked.</p>
    </header>
    <section class="onboarding-body">
      <div data-import-sources class="import-sources"><span class="import-muted">Scanning…</span></div>
      <div class="import-actions">
        <button type="button" class="ghost-button small" data-import-preview>${escapeHtml(t("common.add"))} preview diff</button>
        <button type="button" class="primary-button small" data-import-apply disabled>${escapeHtml(t("common.confirm"))} &amp; Apply Import</button>
      </div>
      <div data-import-status class="import-status" role="status" aria-live="polite"></div>
      <div data-import-diff-wrap hidden>
        <h3>Migration diff (secret-masked)</h3>
        <pre class="importer-diff" data-import-diff></pre>
        <div data-import-conflicts class="import-conflicts"></div>
      </div>
    </section>
    <footer class="onboarding-footer">
      <span class="import-muted">Nothing is written until you confirm.</span>
      <button type="button" class="ghost-button small" data-import-close>${escapeHtml(t("common.close"))}</button>
    </footer>
  </div>`;
}

export function openImporterModal(onDone: (msg: string) => void): void {
  document.querySelectorAll<HTMLElement>(".importer-modal").forEach((node) => node.remove());

  const overlay = document.createElement("div");
  overlay.className = "onboarding-modal importer-modal";
  overlay.setAttribute("role", "dialog");
  overlay.setAttribute("aria-modal", "true");
  overlay.setAttribute("aria-label", "Import AI configuration");
  overlay.innerHTML = overlayMarkup();
  document.body.appendChild(overlay);
  const layer = pushManagedOverlay(overlay, {
    dialog: overlay.querySelector<HTMLElement>(".onboarding-card"),
    initialFocus: overlay.querySelector<HTMLElement>("[data-import-preview], [data-import-close], button"),
  });

  const sourceList = overlay.querySelector<HTMLElement>("[data-import-sources]");
  const status = overlay.querySelector<HTMLElement>("[data-import-status]");
  const diffWrap = overlay.querySelector<HTMLElement>("[data-import-diff-wrap]");
  const diffView = overlay.querySelector<HTMLElement>("[data-import-diff]");
  const conflictsView = overlay.querySelector<HTMLElement>("[data-import-conflicts]");
  const previewButton = overlay.querySelector<HTMLButtonElement>("[data-import-preview]");
  const applyButton = overlay.querySelector<HTMLButtonElement>("[data-import-apply]");

  let sources: ScanSource[] = [];

  const setStatus = (message: string, kind: "info" | "ok" | "error" = "info") => {
    if (!status) return;
    status.textContent = message;
    status.className = `import-status ${kind}`;
  };

  const selectedSources = (): string[] => {
    const checked = overlay.querySelectorAll<HTMLInputElement>("[data-import-source]:checked");
    return Array.from(checked).map((input) => input.value);
  };

  const renderSources = () => {
    if (!sourceList) return;
    if (sources.length === 0) {
      sourceList.innerHTML = `<span class="import-muted">No importable configuration found.</span>`;
      return;
    }
    sourceList.innerHTML = sources
      .map((item) => {
        const label = SOURCE_LABELS[item.source] ?? item.source;
        const paths = Array.isArray(item.paths) ? item.paths : [];
        return `<label class="import-source${item.found ? "" : " unavailable"}">
          <input type="checkbox" data-import-source value="${escapeHtml(item.source)}"${item.found ? " checked" : ""}${item.found ? "" : " disabled"}>
          <span><strong>${escapeHtml(label)}</strong><small>${paths.length ? escapeHtml(paths.join(" · ")) : "not found"}</small></span>
        </label>`;
      })
      .join("");
  };

  const load = async () => {
    try {
      const result = await apiGet<ScanResult>("/api/v1/import/scan");
      sources = Array.isArray(result.sources) ? result.sources : [];
      renderSources();
      const found = sources.filter((item) => item.found).length;
      setStatus(`Detected ${found} importable source${found === 1 ? "" : "s"}.`);
    } catch (error) {
      sourceList!.innerHTML = `<span class="import-error">${escapeHtml(String(error))}</span>`;
      setStatus("Could not scan for configurations.", "error");
    }
  };

  const renderPreview = (result: PreviewResult) => {
    if (diffWrap) diffWrap.hidden = false;
    if (diffView) diffView.innerHTML = highlightSecrets(result.diff || "# no changes\n");
    if (conflictsView) {
      const warnings = Array.isArray(result.warnings) ? result.warnings : [];
      const conflicts = Array.isArray(result.conflicts) ? result.conflicts : [];
      const entries = [...warnings.map((text) => `warning: ${text}`), ...conflicts];
      conflictsView.innerHTML = entries.length
        ? `<strong>Review before applying</strong><ul>${entries.map((text) => `<li>${escapeHtml(text)}</li>`).join("")}</ul>`
        : "";
    }
    if (applyButton) applyButton.disabled = false;
    const count = (result.providers ?? []).length;
    setStatus(`Preview ready · ${count} provider${count === 1 ? "" : "s"} · secrets masked.`, "ok");
  };

  previewButton?.addEventListener("click", () => {
    const selected = selectedSources();
    if (selected.length === 0) {
      setStatus("Select at least one detected source first.", "error");
      return;
    }
    setStatus("Building secret-masked preview…");
    void apiPost<PreviewResult>("/api/v1/import/preview", { sources: selected })
      .then((result) => renderPreview(result))
      .catch((error) => setStatus(`Preview failed: ${String(error)}`, "error"));
  });

  applyButton?.addEventListener("click", () => {
    const selected = selectedSources();
    if (selected.length === 0) {
      setStatus("Select at least one detected source first.", "error");
      return;
    }
    setStatus("Applying import…");
    void apiPost<ApplyResult>("/api/v1/import/apply", { sources: selected, confirm: true })
      .then((result) => {
        const message =
          `Import complete · ${result.providers_added} provider(s) added, ` +
          `${result.mcp_servers_added} MCP server(s) added` +
          `${result.default_model_set ? ", default model set" : ""}.`;
        setStatus(message, "ok");
        layer.close();
        onDone(message);
      })
      .catch((error) => setStatus(`Import failed: ${String(error)}`, "error"));
  });

  overlay.querySelector<HTMLElement>("[data-import-close]")?.addEventListener("click", () => {
    layer.close();
  });

  overlay.addEventListener("click", (event) => {
    if (event.target === overlay) layer.close();
  });

  void load();
}
