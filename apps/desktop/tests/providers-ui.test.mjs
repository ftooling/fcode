// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Provider-management UI checks: the delete button is visible only for
// source = custom entries, and the public list must mark the source.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (rel) => readFileSync(new URL(rel, import.meta.url), "utf8");
const settingsView = read("../src/components/settings-view.ts");
const actionsSettings = read("../src/state/actions-settings.ts");
const admin = read("../src/components/inspector-and-admin.ts");
const shellEvents = read("../src/components/shell-events.ts");

test("delete button is rendered for removable providers but not builtin or vultr", () => {
  assert.match(settingsView, /\(sourceKind === "custom" \|\| Boolean\(provider\.base_url\) \|\| keyCount > 0\) && providerId !== "vultr" \? `<button type="button" class="icon-button small" data-action="delete-provider"/);
  assert.doesNotMatch(settingsView, /\$\{source === "builtin" \? "" : `<button type="button" class="icon-button small" data-action="delete-provider"/);
});

test("public provider list gains explicit source markers", () => {
  assert.match(actionsSettings, /providers\.builtin \?\? \[\]\)\.map\(\(item: Json\) => \(\{ source: "builtin", \.\.\.item \}\)\)/);
  assert.match(actionsSettings, /providers\.custom \?\? \[\]\)\.map\(\(item: Json\) => \(\{ source: "custom", \.\.\.item \}\)\)/);
});

test("settings shell handles delete-provider clicks", () => {
  assert.match(shellEvents, /action === "delete-provider"/);
  assert.match(shellEvents, /apiDelete\(`\/api\/v1\/providers\/\$\{encodeURIComponent\(pid\)\}`\)/);
});

test("delete-provider action calls the daemon and refreshes lists", () => {
  assert.match(admin, /action === "delete-provider"/);
  assert.match(admin, /apiDelete\(`\/api\/v1\/providers\/\$\{encodeURIComponent\(pid\)\}`\)/);
  assert.match(admin, /await loadProvidersManage\(\)/);
});

const wizard = read("../src/components/provider-wizard.ts");
const providerEvents = read("../src/components/inspector-and-admin.ts");
const composer = read("../src/components/composer.ts");
const actionsSession = read("../src/state/actions-session.ts");

test("provider setup defaults to a 2-step catalog and key flow", () => {
  assert.match(wizard, /data-wizard-step="1"/);
  assert.match(wizard, /data-wizard-step="2"/);
  assert.match(wizard, /data-wizard-connect/);
  assert.match(wizard, /data-wizard-connect-key/);
  assert.match(wizard, /data-wizard-advanced/);
  assert.match(wizard, /t\("wizard\.step1Title"\)/);
  assert.match(wizard, /t\("wizard\.advanced"\)/);
  assert.match(providerEvents, /apiPost<Json>\("\/api\/v1\/providers\/connect"/);
});

test("provider wizard routes local probe, catalog search, and connect through the daemon", () => {
  assert.match(actionsSettings, /\/api\/v1\/providers\/local\/probe/);
  assert.match(actionsSettings, /\/api\/v1\/providers\/catalog/);
  assert.match(providerEvents, /openWizardDialog\("custom", 2\)/);
  assert.match(providerEvents, /state\.providerLocalServers/);
});

test("TUI, CLI and Desktop share daemon provider and command surfaces", () => {
  const tuiClient = read("../../../crates/fcode-tui/src/client.rs");
  const tuiSlash = read("../../../crates/fcode-tui/src/runner/slash.rs");
  const cliProviders = read("../../../crates/fcode-daemon/src/cli/providers.rs");
  const cliExtensions = read("../../../crates/fcode-daemon/src/cli/extensions.rs");
  assert.match(tuiClient, /\/api\/v1\/providers\/connect/);
  assert.match(tuiClient, /\/api\/v1\/providers\/local\/probe/);
  assert.match(tuiClient, /\/api\/v1\/commands\/run/);
  assert.match(providerEvents, /\/api\/v1\/providers\/connect/);
  assert.match(actionsSettings, /\/api\/v1\/providers\/local\/probe/);
  assert.match(actionsSession, /\/api\/v1\/commands\/run/);
  assert.match(cliProviders, /\/api\/v1\/providers\/connect/);
  assert.match(cliProviders, /\/api\/v1\/providers\/local\/probe/);
  assert.match(cliExtensions, /\/api\/v1\/commands\/run/);
  assert.match(tuiSlash, /run_plugin_command/);
  assert.match(tuiSlash, /model_with_effort/);
  assert.match(actionsSession, /surface:\s*"desktop"/);
  assert.match(composer, /pluginsRuntime\?\.commands/);
});

test("settings provider list keeps offline providers last", () => {
  assert.match(settingsView, /\.sort\(\(a, b\) => Number\(Boolean\(b\?\.ready\)\) - Number\(Boolean\(a\?\.ready\)\)\)/);
  assert.doesNotMatch(settingsView, /\.sort\(\(a, b\) => Number\(Boolean\(a\?\.ready\)\) - Number\(Boolean\(b\?\.ready\)\)\)/);
});

test("settings provider rows enrich names and hints from catalog metadata", () => {
  // The daemon's managed payload has no name/local/auth_mode fields, so the
  // row must resolve them from the shared catalog/preset metadata by id.
  assert.match(settingsView, /providerDisplayMetaById\(state\)/);
  assert.match(settingsView, /displayMeta\.get\(providerId\)/);
  assert.match(wizard, /export function providerDisplayMetaById\(state: UiState\)/);
  assert.match(actionsSettings, /await loadProviderCatalog\(\)/);
});

test("display name overrides are read from own properties only", () => {
  assert.match(wizard, /Object\.prototype\.hasOwnProperty\.call\(DISPLAY_NAMES, id\)/);
});

test("wizard step two prefers catalog and preset names over the raw provider id", () => {
  assert.match(wizard, /provider\.name \?\? catalogEntry\?\.name \?\? preset\?\.name \?\? provider\.id \?\? pid/);
});

test("mock daemon manage payload matches the real provider_entry shape", () => {
  const mockDaemon = read("../e2e/mock-daemon.mjs");
  assert.match(mockDaemon, /"\/api\/v1\/providers\/manage": \{ providers: providerManageList \}/);
  assert.doesNotMatch(mockDaemon, /"\/api\/v1\/providers\/manage": \{ providers: providerCatalog \}/);
  const manageFactory = /const providerManageEntry = \(id, source, overrides = \{\}\) => \(\{[\s\S]*?\}\);/;
  const factory = mockDaemon.match(manageFactory)?.[0] ?? "";
  for (const forbidden of ["name:", "auth_mode:", "auth:", "local:"]) {
    assert.ok(!factory.includes(forbidden), `provider_entry must not fabricate ${forbidden}`);
  }
});

test("wizard key toggle is wired to the daemon patch endpoint", () => {
  assert.match(wizard, /data-wizard-toggle-key/);
  assert.match(wizard, /data-key-enabled=/);
  assert.match(admin, /\[data-wizard-toggle-key\]/);
  assert.match(admin, /apiPatch\(`\/api\/v1\/providers\/\$\{encodeURIComponent\(pid\)\}\/keys\/\$\{encodeURIComponent\(kid\)\}`/);
  assert.match(admin, /data-wizard-custom[\s\S]*providerWizardAdvanced = true/);
  assert.match(admin, /host\.querySelector<HTMLInputElement>\("\[data-wizard-provider-name\]"\)/);
});
