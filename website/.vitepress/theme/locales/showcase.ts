// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import type { Locale } from './index'

export type ShowcaseTabId = 'desktop' | 'swarm' | 'tui' | 'verticals'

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
    ariaLabel: 'Product showcase',
    tabsAriaLabel: 'Product showcase',
    replay: 'Replay',
    replaying: 'Replaying',
    replayAria: 'Replay showcase sequence',
    copy: 'Copy',
    copied: 'Copied',
    copyAriaPrefix: 'Copy commands:',
    stepCopyAriaPrefix: 'Copy command:',
    stepWord: 'Step',
    sourceNote: 'Real v1.0.6 captures and documented engine facts. No mockup UI.',
    externalNewTab: 'opens in a new tab',
    tabs: [
      {
        id: 'desktop',
        label: 'Desktop',
        product: 'fcode',
        role: 'Tauri v2 desktop workspace',
        status: 'v1.0.6 · shipped',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        title: 'fcode / desktop',
        meta: 'Tauri v2 · loopback daemon',
        summary:
          'One AppShell over the same event-sourced daemon: transcript, diff, swarm, memory, schedules, MCP, Notes, and vertical workbench panels.',
        steps: [
          {
            command: 'fcode --version',
            output: ['fcode 1.0.6'],
            note: 'Release binary with baked short commit SHA; Rust 1.90+ build.',
          },
          {
            command: 'fcode doctor --redact',
            output: [
              'creds: env + ~/.config/fcode/secrets.env (mode 600)',
              'daemon: http://127.0.0.1:8899',
              'siblings: fcode-daemon fcode-tui fcode-mcp',
            ],
            note: 'Checks the data dir, daemon, credentials, and sibling binaries with paths redacted.',
          },
          {
            command: '/notes',
            output: [
              'inspector: Notes (SQLite session_notes, schema v5)',
              'export: Markdown transcript + notes',
            ],
            note: 'v1.0.6 per-session notes stay local to the SQLite journal.',
          },
        ],
        shotsLabel: 'Real v1.0.6 captures from the repository',
        shots: [
          {
            src: '/demo/desktop-dark.png',
            alt: 'fcode Tauri v2 desktop app in dark theme showing a session workspace with tool cards and diff inspector.',
            caption: 'Tauri v2 desktop: sessions, tools, diff review, journal replay.',
            width: 1440,
            height: 900,
          },
          {
            src: '/demo/desktop-light.png',
            alt: 'fcode Tauri v2 desktop app in Bone Light theme showing the same session with a light surface palette.',
            caption: 'Bone Light theme: same daemon state, flat hairline surfaces.',
            width: 1440,
            height: 900,
          },
        ],
        links: [
          { label: 'Getting started', path: 'getting-started' },
          { label: 'Desktop guide', path: 'desktop' },
          { label: 'GitHub', href: GITHUB, external: true },
        ],
      },
      {
        id: 'swarm',
        label: 'Swarm',
        product: 'fcode',
        role: 'Native /swarm orchestration',
        status: 'v1.0.6 · shipped',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        title: 'fcode / swarm',
        meta: 'planner · critic · worktrees',
        summary:
          'The built-in /swarm runs planner and critic as real engine sessions. Workers edit isolated git worktrees with a logical file-lock conflict bus and critic veto.',
        steps: [
          {
            command:
              'fcode swarm --cwd ~/repo --parallel 2 "Add a health-check endpoint and verify it"',
            output: [
              'journal: RunStarted, PlanProposed, CriticReviewed, RunCompleted',
              'workers: isolated worktrees, critic veto before spawn',
              'paths: declared file locks collide on normalized relative paths',
            ],
            note: 'No automatic merge or PR creation; dirty worktrees stay for review.',
          },
          {
            command: 'fcode tree',
            output: [
              'managed worktrees: fcode/<run>-<role>-<index>',
              'branches: isolated per worker',
            ],
            note: 'gix reads repository and worktree state; complex writes stay on git.',
          },
        ],
        shotsLabel: 'Real v1.0.6 capture',
        shots: [
          {
            src: '/demo/desktop-swarm.png',
            alt: 'fcode desktop app showing a native swarm run with planner, critic, worker agents, and journal events.',
            caption: 'Native /swarm: agent tree, file locks, critic review.',
            width: 1440,
            height: 900,
          },
        ],
        links: [
          { label: 'Swarm docs', path: 'swarm' },
          { label: 'GitHub', href: GITHUB, external: true },
        ],
      },
      {
        id: 'tui',
        label: 'TUI',
        product: 'fcode',
        role: 'Ratatui terminal client',
        status: 'v1.0.6 · shipped',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        title: 'fcode / Ratatui TUI',
        meta: 'DECSET 2026 · HTTP + SSE',
        summary:
          'The Ratatui client speaks HTTP and SSE to the daemon and never owns a second history. Inline and fullscreen viewports emit DECSET 2026 synchronized output.',
        steps: [
          {
            command: 'fcode',
            output: [
              'session: shared daemon journal',
              'keys: Ctrl+P palette, Ctrl+T session tree, Ctrl+O diff review',
              'output: DECSET 2026 synchronized frames',
            ],
            note: 'Starts the daemon on demand and forwards --cwd.',
          },
          {
            command: '/note Handoff',
            output: ['note saved: SQLite session_notes', '/notes opens the session note overlay'],
            note: 'v1.0.6 notes mirror the Desktop Inspector.',
          },
        ],
        shotsLabel: 'Real v1.0.6 capture',
        shots: [
          {
            src: '/demo/tui-welcome.png',
            alt: 'fcode Ratatui TUI welcome screen in a 1200x720 terminal showing the session workspace and composer.',
            caption: 'Ratatui TUI: welcome screen, live daemon session.',
            width: 1200,
            height: 720,
          },
        ],
        links: [
          { label: 'CLI and TUI guide', path: 'cli-tui' },
          { label: 'GitHub', href: GITHUB, external: true },
        ],
      },
      {
        id: 'verticals',
        label: 'Vertical Packs',
        product: 'vertical-template',
        role: 'Manifest v2 + declarative panels',
        status: 'v1.0.6 · shipped',
        accentName: 'Steel Slate',
        accentHex: '#64748B',
        title: 'fcode / vertical packs',
        meta: 'bounded JSON · escaped host render',
        summary:
          'Vertical Pack manifest v2 adds [vertical], [[modes]], and host-rendered [[ui_panels]] across sidebar, inspector, topbar_badge, and workbench_tab. Panels return bounded schema_version=1 JSON (256 KiB cap, 15 second timeout).',
        steps: [
          {
            command: 'fcode plugins inspect example-vertical',
            output: [
              'manifest: fcode-plugin.toml v2',
              'modes: /example, /example-run',
              'panels: status_ledger, key_value, table, log_stream',
            ],
            note: 'Example pack lives at examples/plugins/example-vertical.',
          },
          {
            command: '/vertical example',
            output: [
              'mode: focus · permission: plan',
              'panels: escaped host templates, accent #E5484D',
              'MCP bridge inherits canonical session cwd',
            ],
            note: 'Per-session activation via POST /api/v1/sessions/{id}/vertical.',
          },
        ],
        shotsLabel: 'Real v1.0.6 captures',
        shots: [
          {
            src: '/demo/desktop-verticals.png',
            alt: 'fcode desktop app showing a Vertical Pack workbench with declarative release status, details, and checks table panels.',
            caption: 'Vertical Pack v2: topbar badge, sidebar, workbench table, inspector.',
            width: 1440,
            height: 900,
          },
          {
            src: '/demo/desktop-notes.png',
            alt: 'fcode desktop app showing the Inspector Notes tab with two saved SQLite session notes.',
            caption: 'Session Notes: SQLite session_notes in the Desktop Inspector.',
            width: 1440,
            height: 900,
          },
        ],
        links: [
          { label: 'Extension docs', path: 'extensions' },
          { label: 'fsecurity', href: 'https://github.com/ftooling/fsecurity', external: true },
          { label: 'fmath', href: 'https://github.com/ftooling/fmath', external: true },
          { label: 'freverse', href: 'https://github.com/ftooling/freverse', external: true },
        ],
      },
    ],
  },
  tr: {
    ariaLabel: 'Ürün gösterimi',
    tabsAriaLabel: 'Ürün gösterimi',
    replay: 'Yeniden oynat',
    replaying: 'Oynatılıyor',
    replayAria: 'Gösterim dizisini yeniden oynat',
    copy: 'Kopyala',
    copied: 'Kopyalandı',
    copyAriaPrefix: 'Komutları kopyala:',
    stepCopyAriaPrefix: 'Komutu kopyala:',
    stepWord: 'Adım',
    sourceNote: 'Gerçek v1.0.6 kayıtları ve belgelenmiş motor gerçekleri. Sahte arayüz yok.',
    externalNewTab: 'yeni sekmede açılır',
    tabs: [
      {
        id: 'desktop',
        label: 'Desktop',
        product: 'fcode',
        role: 'Tauri v2 masaüstü çalışma alanı',
        status: 'v1.0.6 · yayında',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        title: 'fcode / desktop',
        meta: 'Tauri v2 · loopback daemon',
        summary:
          'Aynı olay kaynaklı daemon üzerinde tek AppShell: transkript, diff, sürü, bellek, zamanlamalar, MCP, Notlar ve dikey çalışma tezgahı panelleri.',
        steps: [
          {
            command: 'fcode --version',
            output: ['fcode 1.0.6'],
            note: 'Kısa commit SHA değeri gömülü sürüm ikilisi; Rust 1.90+ derlemesi.',
          },
          {
            command: 'fcode doctor --redact',
            output: [
              'creds: env + ~/.config/fcode/secrets.env (mode 600)',
              'daemon: http://127.0.0.1:8899',
              'siblings: fcode-daemon fcode-tui fcode-mcp',
            ],
            note: 'Veri dizinini, daemon bağlantısını, kimlik bilgilerini ve kardeş ikilileri yolları redakte ederek denetler.',
          },
          {
            command: '/notes',
            output: [
              'inspector: Notes (SQLite session_notes, schema v5)',
              'export: Markdown transcript + notes',
            ],
            note: 'v1.0.6 oturum başına notlar SQLite günlüğünde yerel kalır.',
          },
        ],
        shotsLabel: 'Depodan gerçek v1.0.6 kayıtları',
        shots: [
          {
            src: '/demo/desktop-dark.png',
            alt: 'fcode Tauri v2 masaüstü uygulaması koyu temada araç kartları ve diff denetçisiyle bir oturum çalışma alanı gösteriyor.',
            caption: 'Tauri v2 masaüstü: oturumlar, araçlar, diff incelemesi, günlük yeniden oynatma.',
            width: 1440,
            height: 900,
          },
          {
            src: '/demo/desktop-light.png',
            alt: 'fcode Tauri v2 masaüstü uygulaması Bone Light temasında aynı oturumu açık yüzey paletiyle gösteriyor.',
            caption: 'Bone Light teması: aynı daemon durumu, düz kılcal çizgili yüzeyler.',
            width: 1440,
            height: 900,
          },
        ],
        links: [
          { label: 'Başlangıç', path: 'getting-started' },
          { label: 'Masaüstü rehberi', path: 'desktop' },
          { label: 'GitHub', href: GITHUB, external: true },
        ],
      },
      {
        id: 'swarm',
        label: 'Swarm',
        product: 'fcode',
        role: 'Yerleşik /swarm orkestrasyonu',
        status: 'v1.0.6 · yayında',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        title: 'fcode / swarm',
        meta: 'planlayıcı · eleştirmen · worktree',
        summary:
          'Yerleşik /swarm planlayıcıyı ve eleştirmeni gerçek motor oturumları olarak çalıştırır. Çalışanlar mantıksal dosya kilidi çakışma veri yolu ve eleştirmen vetosuyla yalıtılmış git worktree ağaçlarını düzenler.',
        steps: [
          {
            command:
              'fcode swarm --cwd ~/repo --parallel 2 "Add a health-check endpoint and verify it"',
            output: [
              'journal: RunStarted, PlanProposed, CriticReviewed, RunCompleted',
              'workers: isolated worktrees, critic veto before spawn',
              'paths: declared file locks collide on normalized relative paths',
            ],
            note: 'Otomatik birleştirme veya PR oluşturma yoktur; kirli worktree ağaçları inceleme için kalır.',
          },
          {
            command: 'fcode tree',
            output: [
              'managed worktrees: fcode/<run>-<role>-<index>',
              'branches: isolated per worker',
            ],
            note: 'gix depo ve worktree durumunu okur; karmaşık yazımlar git üzerinde kalır.',
          },
        ],
        shotsLabel: 'Gerçek v1.0.6 kaydı',
        shots: [
          {
            src: '/demo/desktop-swarm.png',
            alt: 'fcode masaüstü uygulaması planlayıcı, eleştirmen, çalışan ajanlar ve günlük olaylarıyla yerel bir sürü koşusu gösteriyor.',
            caption: 'Yerleşik /swarm: ajan ağacı, dosya kilitleri, eleştirmen incelemesi.',
            width: 1440,
            height: 900,
          },
        ],
        links: [
          { label: 'Sürü dokümanları', path: 'swarm' },
          { label: 'GitHub', href: GITHUB, external: true },
        ],
      },
      {
        id: 'tui',
        label: 'TUI',
        product: 'fcode',
        role: 'Ratatui terminal istemcisi',
        status: 'v1.0.6 · yayında',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        title: 'fcode / Ratatui TUI',
        meta: 'DECSET 2026 · HTTP + SSE',
        summary:
          'Ratatui istemcisi daemon ile HTTP ve SSE konuşur ve ikinci bir geçmiş tutmaz. Satır içi ve tam ekran görünüm alanları DECSET 2026 eşzamanlı çıktısı üretir.',
        steps: [
          {
            command: 'fcode',
            output: [
              'session: shared daemon journal',
              'keys: Ctrl+P palette, Ctrl+T session tree, Ctrl+O diff review',
              'output: DECSET 2026 synchronized frames',
            ],
            note: 'Daemon uygulamasını gerektiğinde başlatır ve --cwd değerini iletir.',
          },
          {
            command: '/note Handoff',
            output: ['note saved: SQLite session_notes', '/notes opens the session note overlay'],
            note: 'v1.0.6 notları Desktop Inspector ile aynıdır.',
          },
        ],
        shotsLabel: 'Gerçek v1.0.6 kaydı',
        shots: [
          {
            src: '/demo/tui-welcome.png',
            alt: 'fcode Ratatui TUI karşılama ekranı 1200x720 terminalde oturum çalışma alanını ve yazım alanını gösteriyor.',
            caption: 'Ratatui TUI: karşılama ekranı, canlı daemon oturumu.',
            width: 1200,
            height: 720,
          },
        ],
        links: [
          { label: 'CLI ve TUI rehberi', path: 'cli-tui' },
          { label: 'GitHub', href: GITHUB, external: true },
        ],
      },
      {
        id: 'verticals',
        label: 'Dikey Paketler',
        product: 'vertical-template',
        role: 'Manifest v2 + bildirimsel paneller',
        status: 'v1.0.6 · yayında',
        accentName: 'Steel Slate',
        accentHex: '#64748B',
        title: 'fcode / dikey paketler',
        meta: 'sınırlı JSON · kaçışlı ana makine çizimi',
        summary:
          'Vertical Pack manifest v2, [vertical], [[modes]] ve ana makinenin çizdiği [[ui_panels]] öğelerini sidebar, inspector, topbar_badge ve workbench_tab alanlarına ekler. Paneller sınırlı schema_version=1 JSON döndürür (256 KiB sınırı, 15 saniye zaman aşımı).',
        steps: [
          {
            command: 'fcode plugins inspect example-vertical',
            output: [
              'manifest: fcode-plugin.toml v2',
              'modes: /example, /example-run',
              'panels: status_ledger, key_value, table, log_stream',
            ],
            note: 'Örnek paket examples/plugins/example-vertical altında yer alır.',
          },
          {
            command: '/vertical example',
            output: [
              'mode: focus · permission: plan',
              'panels: escaped host templates, accent #E5484D',
              'MCP bridge inherits canonical session cwd',
            ],
            note: 'Oturum başına etkinleştirme POST /api/v1/sessions/{id}/vertical ile yapılır.',
          },
        ],
        shotsLabel: 'Gerçek v1.0.6 kayıtları',
        shots: [
          {
            src: '/demo/desktop-verticals.png',
            alt: 'fcode masaüstü uygulaması bildirimsel sürüm durumu, ayrıntı ve denetim tablosu panelleriyle bir Vertical Pack çalışma tezgahı gösteriyor.',
            caption: 'Vertical Pack v2: üst çubuk rozeti, kenar çubuğu, çalışma tezgahı tablosu, denetçi.',
            width: 1440,
            height: 900,
          },
          {
            src: '/demo/desktop-notes.png',
            alt: 'fcode masaüstü uygulaması Inspector Notes sekmesinde kaydedilmiş iki SQLite oturum notunu gösteriyor.',
            caption: 'Oturum Notları: Desktop Inspector içinde SQLite session_notes.',
            width: 1440,
            height: 900,
          },
        ],
        links: [
          { label: 'Eklenti dokümanları', path: 'extensions' },
          { label: 'fsecurity', href: 'https://github.com/ftooling/fsecurity', external: true },
          { label: 'fmath', href: 'https://github.com/ftooling/fmath', external: true },
          { label: 'freverse', href: 'https://github.com/ftooling/freverse', external: true },
        ],
      },
    ],
  },
}
