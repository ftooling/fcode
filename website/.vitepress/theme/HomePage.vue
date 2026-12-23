<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

<script setup lang="ts">
import { onBeforeUnmount, ref } from 'vue'
import { withBase } from 'vitepress'
import SiteHeader from './SiteHeader.vue'
import SiteFooter from './SiteFooter.vue'
import ProductShowcase from './ProductShowcase.vue'

const features = [
  {
    title: 'One event-sourced engine',
    body: 'A single SQLite WAL journal owned by the daemon. CLI, Ratatui TUI, Tauri v2 Desktop, ACP, and MCP clients replay the same session state with no second history.',
  },
  {
    title: 'Zero-config launch, 330 providers',
    body: 'Existing environment keys and loopback OpenAI-compatible servers register on first launch. /connect searches 330 catalog providers. Every route is explicit and an unlisted model fails with ModelNotAllowed before any HTTP request.',
  },
  {
    title: 'A native /swarm',
    body: 'Orchestrator, planner, cross-family critic, and worktree workers run as first-class journaled sessions. A logical file-lock bus catches conflicting writes and critic veto stops workers.',
  },
  {
    title: 'Rust-only runtime',
    body: 'No Python, LiteLLM, Node, or Electron. jiff, rmcp, gix, ratatui 0.30, SQLite, and Tauri v2 in one Cargo workspace with static release binaries.',
  },
]

const releaseItems = [
  {
    title: 'Vertical Pack v2 + Declarative UI panels',
    body: 'Manifest v2 adds [vertical], slash-command [[modes]], and host-rendered [[ui_panels]] across sidebar, inspector, topbar_badge, and workbench_tab from bounded schema_version=1 JSON.',
  },
  {
    title: 'Session Notes',
    body: 'SQLite session_notes (schema v5, cascade delete) with CLI fcode notes list|add|delete|export, TUI /note and /notes, Desktop Inspector Notes, and Markdown transcript export.',
  },
  {
    title: 'Detached daemon turns',
    body: 'Prompts run in daemon-owned tasks and survive client disconnects. async: true, the turn status endpoint, and journal/SSE replay recover results after reconnect.',
  },
  {
    title: 'Workspace mutation locks + SIGKILL recovery',
    body: 'File writes, edits, deletes, and mutating git commands serialize per canonical git worktree root with bounded queueing, structured workspace_lock_busy errors, and OS advisory locks released on SIGKILL.',
  },
  {
    title: 'MCP bridge session cwd',
    body: 'Vertical MCP bridges inherit the canonical session workspace cwd. Panel MCP sources require trust in approval-required sessions and reject config or data directories.',
  },
  {
    title: 'Signing status',
    body: 'SignPath Foundation has approved fcode. Test-signing CI is verified and active; production Authenticode signing turns on once the HSM release certificate is issued. Releases verify with SHA256SUMS.txt until then.',
  },
]

const installRows = [
  {
    id: 'unix',
    label: 'Linux / macOS',
    command: 'curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash',
  },
  {
    id: 'windows',
    label: 'Windows PowerShell',
    command: 'irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex',
  },
  {
    id: 'brew',
    label: 'Homebrew',
    command: 'brew tap ftooling/tap && brew install fcode',
  },
]

const benchmarkRows = [
  { tool: 'fcode', ubuntu: '1.27 ms', windows: '30.92 ms', rss: '4.1 MiB', cold: '1.33 ms', size: '26.6 MB / 19.8 MB' },
  { tool: 'opencode', ubuntu: '105.09 ms', windows: '174.26 ms', rss: '89.1 MiB', cold: '103.21 ms', size: '270.5 MB / 272.6 MB' },
  { tool: 'claude', ubuntu: '11.66 ms', windows: '47.24 ms', rss: '40.8 MiB', cold: '11.46 ms', size: '326.4 MB / 328.5 MB' },
  { tool: 'codex', ubuntu: '42.10 ms', windows: '110.67 ms', rss: '49.7 MiB', cold: '42.40 ms', size: '0.0 MB / 0.0 MB' },
  { tool: 'gemini', ubuntu: '1665.54 ms', windows: '2424.75 ms', rss: '213.6 MiB', cold: '1661.34 ms', size: '0.0 MB / 0.0 MB' },
  { tool: 'aider', ubuntu: '823.50 ms', windows: '1202.65 ms', rss: '75.8 MiB', cold: '838.40 ms', size: '0.0 MB / 0.1 MB' },
]

const verticals = [
  {
    product: 'fsecurity',
    name: 'fsecurity',
    status: 'Preview · v0.1.0',
    role: 'Fail-closed security audit vertical',
    body: 'Scope Guard, redacted evidence ledger, SARIF 2.1.0 export, and /sec-audit plus /hack modes. v0.1.0 publishes a Linux x86_64 tarball with SHA256SUMS.txt; other platforms build from source.',
    repo: 'https://github.com/ftooling/fsecurity',
    release: 'https://github.com/ftooling/fsecurity/releases/tag/v0.1.0',
  },
  {
    product: 'fmath',
    name: 'fmath',
    status: 'Preview · v0.1.0',
    role: 'Proof-carrying exact math vertical',
    body: 'Exact rationals, rational-function equivalence with counterexamples, and a Lean 4 sorry-rejecting QED gate. v0.1.0 publishes Linux fmath, fmath-mcp, the plugin bundle, and SHA256SUMS.txt; other platforms build from source.',
    repo: 'https://github.com/ftooling/fmath',
    release: 'https://github.com/ftooling/fmath/releases/tag/v0.1.0',
  },
  {
    product: 'freverse',
    name: 'freverse',
    status: 'Preview · v0.1.0',
    role: 'Tear down, rebuild with proof',
    body: 'v0.1.0 publishes a Linux x86_64 tarball with SHA256SUMS.txt; other platforms build from source. The pack targets root-cause rebuild workflows with evidence-first verification.',
    repo: 'https://github.com/ftooling/freverse',
    release: 'https://github.com/ftooling/freverse/releases/tag/v0.1.0',
  },
  {
    product: 'vertical-template',
    name: 'vertical-template',
    status: 'Source · v0.1.0',
    role: 'Reusable Vertical Pack v2 scaffold',
    body: 'Vertical Pack manifest v2, declarative UI panels, rmcp 3.14 stdio MCP server with SHA-256 schema lock, and pinned CI, cargo-deny, and hygiene gates. v0.1.0 is a source release with no binary assets.',
    repo: 'https://github.com/ftooling/vertical-template',
    release: 'https://github.com/ftooling/vertical-template/releases/tag/v0.1.0',
  },
]

const standards = [
  { name: 'MCP 2026-07-28', detail: 'Server over stdio with SHA-256 locked tool schemas; per-session external client over stdio, Streamable HTTP, and SSE. Pinned rmcp 3.14.0.' },
  { name: 'ACP v1 and v2', detail: 'fcode acp --protocol 1|2 with real engine sessions, per-session journal, cooperative cancellation.' },
  { name: 'Provider wire formats', detail: 'OpenAI chat completions, OpenAI Responses, Anthropic Messages, Gemini generateContent, Vertex AI generateContent with pure-Rust ADC/OAuth2.' },
  { name: 'OpenTelemetry GenAI', detail: 'gen_ai.chat spans with local SQLite TelemetryStore; OTLP export opt-in and off by default; prompt capture separately opt-in.' },
  { name: 'SQLite WAL + FTS5 + sqlite-vec', detail: 'Append-only journal, frozen memory snapshots, one writer lock per journal, 384-dimensional vectors with RRF k=60.' },
]

const copiedId = ref('')
let copyTimer: ReturnType<typeof setTimeout> | undefined

async function copyCommand(id: string, command: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(command)
    copiedId.value = id
    if (copyTimer) clearTimeout(copyTimer)
    copyTimer = setTimeout(() => {
      copiedId.value = ''
    }, 2000)
  } catch {
    copiedId.value = ''
  }
}

onBeforeUnmount(() => {
  if (copyTimer) clearTimeout(copyTimer)
})
</script>

<template>
  <div class="home">
    <a class="skip-link" href="#main-content">Skip to content</a>
    <SiteHeader />

    <main id="main-content">
      <section class="hero" aria-labelledby="hero-title">
        <div class="ft-container hero-grid">
          <div class="hero-copy">
            <p class="kicker">FCODE / v1.0.6 / NATIVE RUST</p>
            <h1 id="hero-title" class="hero-title">
              One daemon.
              <span class="hero-title-accent">Every surface.</span>
            </h1>
            <p class="hero-lead">
              fcode is a native Rust coding-agent harness. Human intent in, verified
              software change out: one event-sourced daemon behind a Ratatui terminal,
              a Tauri v2 desktop app, a CLI, MCP, ACP, and built-in /swarm.
            </p>
            <div class="hero-actions">
              <a class="btn btn-primary" :href="withBase('/getting-started')">Get Started</a>
              <a class="btn btn-ghost" :href="withBase('/cli-tui')">CLI &amp; TUI</a>
              <a class="btn btn-ghost" href="https://github.com/ftooling/fcode" target="_blank" rel="noopener noreferrer">
                View on GitHub<span class="sr-only"> (opens in new tab)</span>
              </a>
            </div>
            <div class="hero-release-row">
              <div class="hero-release-meta">
                <span class="hero-mascot">
                  <img :src="withBase('/fcode-mascot.svg')" width="44" height="44" alt="fcode companion mascot" decoding="async" />
                </span>
                <span class="hero-release-label">Latest release</span>
                <a class="mono-tag hero-version" href="https://github.com/ftooling/fcode/releases/tag/v1.0.6" target="_blank" rel="noopener noreferrer">
                  v1.0.6<span class="sr-only"> release (opens in new tab)</span>
                </a>
                <span class="hero-release-date">2026-12-23</span>
              </div>
              <a class="hero-release-link" href="https://github.com/ftooling/fcode/releases/tag/v1.0.6" target="_blank" rel="noopener noreferrer">
                Release notes<span class="sr-only"> (opens in new tab)</span>
              </a>
            </div>
          </div>

          <div class="hero-showcase">
            <ProductShowcase />
          </div>
        </div>
      </section>

      <section id="engine" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">01 / ARCHITECTURE</p>
            <h2 class="section-title">One engine, every front end.</h2>
            <p class="section-lead">
              Most agents keep separate histories per surface. fcode keeps one append-only
              journal and projects it into every client.
            </p>
          </div>
          <div class="feature-grid">
            <article v-for="(feature, index) in features" :key="feature.title" class="feature-card">
              <span class="feature-num mono-label">{{ String(index + 1).padStart(2, '0') }}</span>
              <h3>{{ feature.title }}</h3>
              <p>{{ feature.body }}</p>
            </article>
          </div>
        </div>
      </section>

      <section id="release" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">02 / SHIPPED IN v1.0.6</p>
            <h2 class="section-title">Vertical substrate, notes, detached turns, locks.</h2>
            <p class="section-lead">
              Every item below is implemented and tested in the v1.0.6 tree. Historical
              release notes stay in the changelog and releases feed.
            </p>
          </div>
          <div class="ledger release-ledger">
            <article v-for="(item, index) in releaseItems" :key="item.title" class="ledger-row">
              <span class="ledger-num mono-tag">{{ String(index + 1).padStart(2, '0') }}</span>
              <h3 class="ledger-title">{{ item.title }}</h3>
              <p class="ledger-body">{{ item.body }}</p>
            </article>
          </div>
        </div>
      </section>

      <section id="install" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">03 / INSTALL</p>
            <h2 class="section-title">Install v1.0.6 and verify SHA256SUMS.txt.</h2>
            <p class="section-lead">
              Release installers, archives, checksums, and the Windows NSIS desktop bundle
              are published on GitHub Releases.
              <a class="text-link" href="https://github.com/ftooling/fcode/releases/tag/v1.0.6" target="_blank" rel="noopener noreferrer">
                Open release<span class="sr-only"> (opens in new tab)</span>
              </a>
            </p>
          </div>
          <div class="install-list">
            <div v-for="row in installRows" :key="row.id" class="install-row">
              <span class="mono-label">{{ row.label }}</span>
              <code class="install-command">{{ row.command }}</code>
              <button type="button" class="copy-control" :class="{ 'is-copied': copiedId === row.id }" :aria-label="`Copy ${row.label} install command`" @click="copyCommand(row.id, row.command)">
                {{ copiedId === row.id ? 'Copied' : 'Copy' }}
              </button>
            </div>
          </div>
          <p class="section-note">
            <span>Binaries:</span> fcode, fcode-daemon, fcode-tui, fcode-mcp, and the Tauri v2 desktop app.
            <span class="note-sep">·</span>
            <a class="text-link" :href="withBase('/getting-started')">Build from source</a>
          </p>
          <span class="sr-only" role="status" aria-live="polite">{{ copiedId ? 'Copied' : '' }}</span>
        </div>
      </section>

      <section id="benchmarks" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">04 / BENCHMARKS</p>
            <h2 class="section-title">Measured on CI runners, same job, same runner.</h2>
            <p class="section-lead">
              v1.0.6 evidence from GitHub-hosted ubuntu-latest and windows-latest in one
              benchmark run against all installable CLI competitors.
            </p>
          </div>
          <div class="table-wrap">
            <table class="bench-table">
              <thead>
                <tr>
                  <th>Tool</th>
                  <th>Ubuntu --version warm</th>
                  <th>Windows --version warm</th>
                  <th>Ubuntu peak RSS</th>
                  <th>Cold --version (Ubuntu)</th>
                  <th>Binary (Ubuntu / Windows)</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="row in benchmarkRows" :key="row.tool">
                  <td><code>{{ row.tool }}</code></td>
                  <td>{{ row.ubuntu }}</td>
                  <td>{{ row.windows }}</td>
                  <td>{{ row.rss }}</td>
                  <td>{{ row.cold }}</td>
                  <td>{{ row.size }}</td>
                </tr>
              </tbody>
            </table>
          </div>
          <p class="table-note">
            Internal engine metrics: daemon idle RSS <strong>15.1 MiB</strong> (10 sessions
            <strong>16.1 MiB</strong>), LINE#HASH <strong>46,269 edits/s</strong> Ubuntu /
            <strong>30,276 edits/s</strong> Windows, in-process MCP dispatch
            <strong>0.42 ms</strong>, hybrid memory <strong>2.72 ms</strong>, Hermes
            Harness-Bench <strong>7/7 (100.0%)</strong> in <strong>5.03 ms</strong>.
            Cells marked N/A mean the official package was not measured.
          </p>
          <div class="section-links">
            <a class="text-link" :href="withBase('/benchmarks')">Full methodology and tables</a>
            <a class="text-link" href="https://github.com/ftooling/fcode/actions/runs/51396888809" target="_blank" rel="noopener noreferrer">
              CI run 51396888809<span class="sr-only"> (opens in new tab)</span>
            </a>
          </div>
        </div>
      </section>

      <section id="verticals" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">05 / VERTICAL PACKS</p>
            <h2 class="section-title">Shipped verticals, honest boundaries.</h2>
            <p class="section-lead">
              Vertical packs extend fcode with declarative panels, modes, and MCP bridges
              without bundling vertical code into the core binary.
            </p>
          </div>
          <div class="vertical-grid">
            <article v-for="pack in verticals" :key="pack.product" class="vertical-card" :data-product="pack.product">
              <div class="vertical-head">
                <div>
                  <h3 class="vertical-name">{{ pack.name }}</h3>
                  <p class="vertical-role">{{ pack.role }}</p>
                </div>
                <span class="status-stamp">{{ pack.status }}</span>
              </div>
              <p class="vertical-body">{{ pack.body }}</p>
              <div class="vertical-links">
                <a class="text-link" :href="pack.repo" target="_blank" rel="noopener noreferrer">
                  GitHub<span class="sr-only"> (opens in new tab)</span>
                </a>
                <a class="text-link" :href="pack.release" target="_blank" rel="noopener noreferrer">
                  Release v0.1.0<span class="sr-only"> (opens in new tab)</span>
                </a>
              </div>
            </article>
          </div>
        </div>
      </section>

      <section id="standards" class="section">
        <div class="ft-container">
          <div class="section-head">
            <p class="kicker">06 / OPEN STANDARDS</p>
            <h2 class="section-title">Protocols fcode does not own, pinned in the tree.</h2>
            <p class="section-lead">
              Exact protocol and crate versions come from the lockfile and negotiation
              code, so every claim can be checked against source.
            </p>
          </div>
          <div class="ledger standard-ledger">
            <article v-for="standard in standards" :key="standard.name" class="ledger-row">
              <span class="ledger-num mono-label">STD</span>
              <h3 class="ledger-title">{{ standard.name }}</h3>
              <p class="ledger-body">{{ standard.detail }}</p>
            </article>
          </div>
          <div class="section-links">
            <a class="text-link" :href="withBase('/standards')">Open Standards reference</a>
            <a class="text-link" :href="withBase('/security')">Security model</a>
          </div>
        </div>
      </section>

      <section id="name" class="section">
        <div class="ft-container name-grid">
          <div>
            <p class="kicker">07 / ABOUT THE NAME</p>
            <h2 class="section-title">fcode everywhere it counts.</h2>
            <p class="section-lead">
              The formal name is fcode: binaries, packages, URLs, search, and install
              commands. The wordmark also has a playful reveal on hover or focus. The
              playful spelling never appears in commands or package IDs.
            </p>
          </div>
          <div class="name-badge">
            <img :src="withBase('/fcode-mascot.svg')" width="72" height="72" alt="fcode companion mascot" decoding="async" />
            <div>
              <p class="mono-label">NATIVE RUST HARNESS</p>
              <p class="name-facts">CLI · Ratatui TUI · Tauri v2 Desktop · MCP · ACP · /swarm · 330 providers</p>
            </div>
          </div>
        </div>
      </section>
    </main>

    <SiteFooter />
  </div>
</template>
