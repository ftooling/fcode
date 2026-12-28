// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import type { Locale } from './index'

export type ShowcaseTabId = 'fcode' | 'fsecurity' | 'fmath' | 'freverse'

export interface ShowcaseStep {
  command: string
  output: string[]
  note: string
}

export interface ShowcaseShot {
  src: string
  alt: string
  caption: string
  width: number
  height: number
}

export interface ShowcaseLink {
  label: string
  path?: string
  href?: string
  external?: boolean
}

export interface ShowcaseTab {
  id: ShowcaseTabId
  label: string
  product: string
  role: string
  status: string
  accentName: string
  accentHex: string
  title: string
  meta: string
  summary: string
  steps: ShowcaseStep[]
  shotsLabel: string
  shots: ShowcaseShot[]
  links: ShowcaseLink[]
}

export interface ShowcaseCopy {
  ariaLabel: string
  tabsAriaLabel: string
  replay: string
  replaying: string
  replayAria: string
  copy: string
  copied: string
  copyAriaPrefix: string
  stepCopyAriaPrefix: string
  stepWord: string
  sourceNote: string
  externalNewTab: string
  tabs: ShowcaseTab[]
}

const GITHUB = 'https://github.com/ftooling/fcode'

export const SHOWCASE_COPY: Record<Locale, ShowcaseCopy> = {
  en: {
    ariaLabel: 'Command explorer',
    tabsAriaLabel: 'Choose a product surface',
    replay: 'Replay',
    replaying: 'Replaying',
    replayAria: 'Replay command sequence',
    copy: 'Copy',
    copied: 'Copied',
    copyAriaPrefix: 'Copy commands:',
    stepCopyAriaPrefix: 'Copy command:',
    stepWord: 'Step',
    sourceNote: 'Commands and extracted output lines come from real tool runs and repository files.',
    externalNewTab: 'opens in a new tab',
    tabs: [
      {
        id: 'fcode',
        label: 'fcode',
        product: 'fcode',
        role: 'Native Rust coding agent',
        status: 'Stable · v1.0.10',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        title: 'fcode / cli + journal',
        meta: 'CLI / TUI / Desktop',
        summary:
          'One event-sourced daemon behind the CLI, Ratatui TUI, and Tauri v2 desktop app. v1.0.10 adds daemon hardening, SSRF-safe redirects, EN/TR polish, fcode attach, and system tray panels, session notes, detached turns, and MCP bridge session cwd.',
        steps: [
          {
            command: 'fcode --version',
            output: ['fcode 1.0.10'],
            note: 'Static Rust binary shipped for Linux, macOS, and Windows.',
          },
          {
            command: 'fcode doctor --redact',
            output: [
              'creds: env + ~/.config/fcode/secrets.env (mode 600)',
              'daemon: http://127.0.0.1:8899',
              'siblings: fcode-daemon fcode-tui fcode-mcp',
            ],
            note: 'Checks the data directory, daemon, credentials, and sibling binaries with paths redacted.',
          },
          {
            command:
              'fcode swarm --cwd ~/repo --parallel 2 "Add a health-check endpoint and verify it"',
            output: [
              'journal: RunStarted, PlanProposed, CriticReviewed, RunCompleted',
              'workers: isolated git worktrees, critic veto before spawn',
            ],
            note: 'Built-in /swarm runs planner and critic as real engine sessions, not prompt tricks.',
          },
        ],
        shotsLabel: '',
        shots: [],
        links: [
          { label: 'Getting started', path: 'getting-started' },
          { label: 'GitHub', href: GITHUB, external: true },
        ],
      },
      {
        id: 'fsecurity',
        label: 'fsecurity',
        product: 'fsecurity',
        role: 'Scope-bound security audit vertical',
        status: 'Preview · v0.1.0',
        accentName: 'Signal Amber',
        accentHex: '#F59E0B',
        title: 'fsecurity / /sec-audit + /hack',
        meta: 'Scope Guard + ledger',
        summary:
          'Fail-closed Scope Guard, redacted evidence ledger, SARIF 2.1.0 exports, and /sec-audit plus /hack modes inside fcode. v0.1.0 Linux preview release ships a tarball with SHA256SUMS.txt.',
        steps: [
          {
            command: 'fsecurity scope init --path scope.toml --mode active --loopback',
            output: ['wrote scope.toml', 'next: edit url_prefixes/cidrs for your authorized targets'],
            note: 'Strict allowlist: nothing is in scope until you add it.',
          },
          {
            command:
              'fsecurity scope check --scope scope.toml http://127.0.0.1:8080/ --probe active --json',
            output: ['"allowed": true', '"target": "local-lab"', '"resolved": ["127.0.0.1"]'],
            note: 'Loopback requires both an explicit flag and a matching CIDR or URL prefix.',
          },
          {
            command:
              'fsecurity scope check --scope scope.toml https://example.com/ --probe active --json',
            output: [
              '"allowed": false',
              '"code": "prefix_not_allowed"',
              'URL `https://example.com/` is outside the allowlisted URL prefixes',
            ],
            note: 'Out-of-scope targets fail closed before any socket opens.',
          },
        ],
        shotsLabel: '',
        shots: [],
        links: [
          { label: 'GitHub', href: 'https://github.com/ftooling/fsecurity', external: true },
          { label: 'Release v0.1.0', href: 'https://github.com/ftooling/fsecurity/releases/tag/v0.1.0', external: true },
        ],
      },
      {
        id: 'fmath',
        label: 'fmath',
        product: 'fmath',
        role: 'Proof-carrying exact math vertical',
        status: 'Preview · v0.1.0',
        accentName: 'Proof Cobalt',
        accentHex: '#3B82F6',
        title: 'fmath / /math + /prove',
        meta: 'Exact engine + proof ledger',
        summary:
          'Exact rationals, rational-function equivalence, deterministic counterexamples, and a Lean 4 sorry-rejecting QED gate. /math and /prove modes inside fcode. v0.1.0 Linux preview release ships fmath, fmath-mcp, and the plugin bundle.',
        steps: [
          {
            command: 'fmath eval "(x + 1/6) / 2" --var x=1/3 --json',
            output: ['"canonical": "1/4"', '"numerator": "1"', '"denominator": "4"'],
            note: 'Exact rational arithmetic in lowest terms: 1/4, not 0.25.',
          },
          {
            command: 'fmath check-equiv "(x + 1)^2" "x^2 + 2*x + 1" --json',
            output: [
              '"equivalent": true',
              '"status": "equivalent"',
              '"method": "rational_function_normalization"',
            ],
            note: 'Identity proven by cross-multiplying the rational functions.',
          },
          {
            command: 'fmath check-equiv "(x + 1)^2" "x^2 + 2*x + 2" --json',
            output: [
              '"equivalent": false',
              '"status": "not_equivalent"',
              '"counterexample": {"x": "-3", "lhs": "4", "rhs": "5"}',
            ],
            note: 'A false identity is refuted with a concrete counterexample, never hand-waved.',
          },
        ],
        shotsLabel: '',
        shots: [],
        links: [
          { label: 'GitHub', href: 'https://github.com/ftooling/fmath', external: true },
          { label: 'Release v0.1.0', href: 'https://github.com/ftooling/fmath/releases/tag/v0.1.0', external: true },
        ],
      },
      {
        id: 'freverse',
        label: 'freverse',
        product: 'freverse',
        role: 'Static-first reverse engineering vertical',
        status: 'Preview · v0.1.0',
        accentName: 'Acid Lime',
        accentHex: '#84CC16',
        title: 'freverse / /reverse + /decompile',
        meta: 'static-only + evidence ledger',
        summary:
          'Pure-Rust ELF, PE, and Mach-O inspection with goblin 0.10.7, bounded imports and strings, a SQLite evidence ledger, 10 schema-locked MCP tools, and /reverse plus /decompile modes. M0 is static-only and fail-closed.',
        steps: [
          {
            command: 'freverse --version',
            output: ['freverse 0.1.0'],
            note: 'Static Rust binary shipped for Linux x86_64; build from source elsewhere.',
          },
          {
            command: 'freverse inspect ~/.local/bin/freverse --json',
            output: [
              '"format": "elf64"',
              '"kind": "pie"',
              '"arch": "x86_64"',
            ],
            note: 'Parses bytes only and records the target, functions, and notes in .freverse/ledger.sqlite.',
          },
          {
            command: 'freverse doctor --json',
            output: [
              '"static_only": true',
              '"enabled": false',
              '"status": "disabled"',
            ],
            note: 'Dynamic execution is disabled and fails closed; artifacts are never executed.',
          },
        ],
        shotsLabel: '',
        shots: [],
        links: [
          { label: 'GitHub', href: 'https://github.com/ftooling/freverse', external: true },
          { label: 'Release v0.1.0', href: 'https://github.com/ftooling/freverse/releases/tag/v0.1.0', external: true },
        ],
      },
    ],
  },
  tr: {
    ariaLabel: 'Komut gezgini',
    tabsAriaLabel: 'Ürün yüzeyi seç',
    replay: 'Tekrar oynat',
    replaying: 'Oynatılıyor',
    replayAria: 'Komut dizisini tekrar oynat',
    copy: 'Kopyala',
    copied: 'Kopyalandı',
    copyAriaPrefix: 'Komutları kopyala:',
    stepCopyAriaPrefix: 'Komutu kopyala:',
    stepWord: 'Adım',
    sourceNote: 'Komutlar ve seçilen çıktı satırları gerçek araç çalıştırmalarından ve depo dosyalarından alındı.',
    externalNewTab: 'yeni sekmede açılır',
    tabs: [
      {
        id: 'fcode',
        label: 'fcode',
        product: 'fcode',
        role: 'Yerel Rust kodlama ajanı',
        status: 'Kararlı sürüm · v1.0.10',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        title: 'fcode / cli + günlük',
        meta: 'CLI / TUI / Masaüstü',
        summary:
          'CLI, Ratatui TUI ve Tauri v2 masaüstü uygulamasının arkasında tek olay kaynaklı daemon. v1.0.10; daemon sertleştirme, SSRF korumalı yönlendirme, EN/TR düzeltmeleri, fcode attach ve sistem tepsisi panelleri, oturum notları, arka plan turları ve MCP köprü oturumu çalışma dizini (cwd) ekler.',
        steps: [
          {
            command: 'fcode --version',
            output: ['fcode 1.0.10'],
            note: 'Linux, macOS ve Windows için yayınlanan statik Rust ikilisi.',
          },
          {
            command: 'fcode doctor --redact',
            output: [
              'creds: env + ~/.config/fcode/secrets.env (mode 600)',
              'daemon: http://127.0.0.1:8899',
              'siblings: fcode-daemon fcode-tui fcode-mcp',
            ],
            note: 'Veri dizinini, daemon’ı, kimlik bilgilerini ve kardeş ikilileri yolları gizleyerek denetler.',
          },
          {
            command:
              'fcode swarm --cwd ~/repo --parallel 2 "Add a health-check endpoint and verify it"',
            output: [
              'journal: RunStarted, PlanProposed, CriticReviewed, RunCompleted',
              'workers: isolated git worktrees, critic veto before spawn',
            ],
            note: 'Yerleşik /swarm; planlayıcı ve eleştirmeni istem hilesi değil gerçek motor oturumları olarak çalıştırır.',
          },
        ],
        shotsLabel: '',
        shots: [],
        links: [
          { label: 'Başlangıç', path: 'getting-started' },
          { label: 'GitHub', href: GITHUB, external: true },
        ],
      },
      {
        id: 'fsecurity',
        label: 'fsecurity',
        product: 'fsecurity',
        role: 'Kapsam sınırlı güvenlik denetimi dikeyi',
        status: 'Önizleme · v0.1.0',
        accentName: 'Signal Amber',
        accentHex: '#F59E0B',
        title: 'fsecurity / /sec-audit + /hack',
        meta: 'Scope Guard + kanıt defteri',
        summary:
          'Güvenli varsayılan (fail-closed) Scope Guard, gizlenmiş kanıt defteri, SARIF 2.1.0 çıktısı ve fcode içinde /sec-audit ile /hack kipleri. v0.1.0 Linux önizleme sürümü SHA256SUMS.txt ile arşiv yayınlar; diğer platformlar kaynaktan derlenir.',
        steps: [
          {
            command: 'fsecurity scope init --path scope.toml --mode active --loopback',
            output: ['wrote scope.toml', 'next: edit url_prefixes/cidrs for your authorized targets'],
            note: 'Sıkı izin listesi: hedef ekleyene kadar hiçbir şey kapsamda değildir.',
          },
          {
            command:
              'fsecurity scope check --scope scope.toml http://127.0.0.1:8080/ --probe active --json',
            output: ['"allowed": true', '"target": "local-lab"', '"resolved": ["127.0.0.1"]'],
            note: 'Loopback için açık bayrak ve eşleşen CIDR ya da URL öneki gerekir.',
          },
          {
            command:
              'fsecurity scope check --scope scope.toml https://example.com/ --probe active --json',
            output: [
              '"allowed": false',
              '"code": "prefix_not_allowed"',
              'URL `https://example.com/` is outside the allowlisted URL prefixes',
            ],
            note: 'Kapsam dışı hedefler daha soket açılmadan reddedilir.',
          },
        ],
        shotsLabel: '',
        shots: [],
        links: [
          { label: 'GitHub', href: 'https://github.com/ftooling/fsecurity', external: true },
          { label: 'v0.1.0 sürümü', href: 'https://github.com/ftooling/fsecurity/releases/tag/v0.1.0', external: true },
        ],
      },
      {
        id: 'fmath',
        label: 'fmath',
        product: 'fmath',
        role: 'Doğrulama kanıtı üreten matematik aracı',
        status: 'Önizleme · v0.1.0',
        accentName: 'Proof Cobalt',
        accentHex: '#3B82F6',
        title: 'fmath / /math + /prove',
        meta: 'Kesin motor + kanıt defteri',
        summary:
          'Kesin rasyoneller, rasyonel fonksiyon denkliği, deterministik karşı örnekler ve sorry reddeden Lean 4 QED kapısı. fcode içinde /math ve /prove kipleri. v0.1.0 Linux önizleme sürümü fmath, fmath-mcp ve eklenti paketini yayınlar.',
        steps: [
          {
            command: 'fmath eval "(x + 1/6) / 2" --var x=1/3 --json',
            output: ['"canonical": "1/4"', '"numerator": "1"', '"denominator": "4"'],
            note: 'En sade biçimde kesin rasyonel aritmetik: 0.25 değil 1/4.',
          },
          {
            command: 'fmath check-equiv "(x + 1)^2" "x^2 + 2*x + 1" --json',
            output: [
              '"equivalent": true',
              '"status": "equivalent"',
              '"method": "rational_function_normalization"',
            ],
            note: 'Özdeşlik, rasyonel fonksiyonlar çapraz çarpılarak kanıtlanır.',
          },
          {
            command: 'fmath check-equiv "(x + 1)^2" "x^2 + 2*x + 2" --json',
            output: [
              '"equivalent": false',
              '"status": "not_equivalent"',
              '"counterexample": {"x": "-3", "lhs": "4", "rhs": "5"}',
            ],
            note: 'Yanlış özdeşlik somut karşı örnekle çürütülür, elle geçiştirilmez.',
          },
        ],
        shotsLabel: '',
        shots: [],
        links: [
          { label: 'GitHub', href: 'https://github.com/ftooling/fmath', external: true },
          { label: 'v0.1.0 sürümü', href: 'https://github.com/ftooling/fmath/releases/tag/v0.1.0', external: true },
        ],
      },
      {
        id: 'freverse',
        label: 'freverse',
        product: 'freverse',
        role: 'Statik öncelikli tersine mühendislik dikeyi',
        status: 'Önizleme · v0.1.0',
        accentName: 'Acid Lime',
        accentHex: '#84CC16',
        title: 'freverse / /reverse + /decompile',
        meta: 'yalnızca statik + kanıt defteri',
        summary:
          'goblin 0.10.7 ile saf Rust ELF, PE ve Mach-O incelemesi; sınırlı import ve string çıkarımı, SQLite kanıt defteri, 10 şema kilitli MCP aracı ve /reverse ile /decompile kipleri. M0 yalnızca statiktir ve fail-closed çalışır.',
        steps: [
          {
            command: 'freverse --version',
            output: ['freverse 0.1.0'],
            note: 'Linux x86_64 için yayınlanan statik Rust ikilisi; diğer platformlarda Rust 1.90+ ile kaynaktan derlenir.',
          },
          {
            command: 'freverse inspect ~/.local/bin/freverse --json',
            output: ['"format": "elf64"', '"kind": "pie"', '"arch": "x86_64"'],
            note: 'Yalnızca baytları ayrıştırır; hedefi, fonksiyonları ve notları .freverse/ledger.sqlite içine kaydeder.',
          },
          {
            command: 'freverse doctor --json',
            output: ['"static_only": true', '"enabled": false', '"status": "disabled"'],
            note: 'Dinamik çalıştırma kapalıdır ve istekleri reddeder; çıktılar asla çalıştırılmaz.',
          },
        ],
        shotsLabel: '',
        shots: [],
        links: [
          { label: 'GitHub', href: 'https://github.com/ftooling/freverse', external: true },
          { label: 'v0.1.0 sürümü', href: 'https://github.com/ftooling/freverse/releases/tag/v0.1.0', external: true },
        ],
      },
    ],
  },
}
