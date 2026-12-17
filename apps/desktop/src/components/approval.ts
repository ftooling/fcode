// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Engine-backed tool approval card.

import { t } from "../i18n";
import type { Json } from "../lib/format";
import { escapeHtml } from "../lib/format";

export type ApprovalDecision = "approve" | "approve_for_session" | "deny";

export function approvalMarkup(approval: Json | null, inspect: boolean): string {
  if (!approval || String(approval.state ?? "pending") !== "pending") return "";
  const args = approval.arguments ?? {};
  const summaryFallback = t("approval.toolCallFallback");
  return `<div class="approval-card" role="alertdialog" aria-label="${escapeHtml(t("approval.title"))}">
    <div class="approval-head" title="${escapeHtml(String(approval.approval_id ?? ""))}">
      <span class="approval-kind">${escapeHtml(String(approval.kind ?? "other"))}</span>
      <span class="approval-summary" title="${escapeHtml(String(approval.summary ?? summaryFallback))}">${escapeHtml(String(approval.summary ?? summaryFallback))}</span>
    </div>
    ${inspect ? `<pre class="approval-args">${escapeHtml(JSON.stringify(args, null, 2))}</pre>` : ""}
    <div class="approval-actions">
      <button type="button" class="primary-button" data-approval="approve">${escapeHtml(t("approval.allowOnce"))}</button>
      <button type="button" class="ghost-button" data-approval="approve_for_session">${escapeHtml(t("approval.allowSession"))}</button>
      <button type="button" class="ghost-button danger" data-approval="deny">${escapeHtml(t("approval.deny"))}</button>
      <button type="button" class="ghost-button" data-approval-inspect="1">${escapeHtml(inspect ? t("approval.hideArgs") : t("approval.inspectArgs"))}</button>
    </div>
  </div>`;
}
