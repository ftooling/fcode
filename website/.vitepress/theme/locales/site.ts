// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { docsRoute, portalUrl, type Locale } from './index'

export interface NavLinkCopy {
  label: string
  path?: string
  portalPath?: string
  githubRelease?: boolean
  external?: boolean
  targetSelf?: boolean
}

export interface FooterLinkCopy {
  label: string
  path?: string
  href?: string
  targetSelf?: boolean
}

export interface SiteChromeCopy {
  navLinks: { label: string; path: string }[]
  portalLabel: string
  blogLabel: string
  githubLabel: string
  externalLabel: string
  releaseNote: string
  footer: {
    tagline: string
    headings: { docs: string; ecosystem: string; project: string }
    docs: { label: string; path: string }[]
    ecosystem: FooterLinkCopy[]
    project: FooterLinkCopy[]
    legal: string
    copyright: string
  }
}

export function siteChrome(locale: Locale): SiteChromeCopy {
  const isTr = locale === 'tr'
  const portal = portalUrl(locale)
  const blog = portalUrl(locale, 'blog/')
  return {
    navLinks: isTr
      ? [
          { label: 'Rehber', path: 'getting-started' },
          { label: 'CLI & TUI', path: 'cli-tui' },
          { label: 'Masaüstü', path: 'desktop' },
          { label: 'Sürü', path: 'swarm' },
          { label: 'Kıyaslamalar', path: 'benchmarks' },
        ]
      : [
          { label: 'Guide', path: 'getting-started' },
          { label: 'CLI & TUI', path: 'cli-tui' },
          { label: 'Desktop', path: 'desktop' },
          { label: 'Swarm', path: 'swarm' },
          { label: 'Benchmarks', path: 'benchmarks' },
        ],
    portalLabel: 'ftooling.dev',
    blogLabel: 'Blog',
    githubLabel: 'GitHub',
    externalLabel: isTr ? 'yeni sekmede açılır' : 'opens in a new tab',
    releaseNote: isTr ? 'sürümü' : 'release',
    footer: {
      tagline: isTr
        ? 'Yerel kodlama ajanı iskeleti. Ratatui terminali, Tauri v2 masaüstü uygulaması, CLI, MCP, ACP ve yerleşik /swarm arkasında tek olay kaynaklı Rust daemon.'
        : 'Native coding-agent harness. One event-sourced Rust daemon behind a Ratatui terminal, a Tauri v2 desktop app, a CLI, MCP, ACP, and built-in /swarm.',
      headings: isTr
        ? { docs: 'Dokümanlar', ecosystem: 'Ekosistem', project: 'Proje' }
        : { docs: 'Docs', ecosystem: 'Ecosystem', project: 'Project' },
      docs: isTr
        ? [
            { label: 'Başlangıç', path: 'getting-started' },
            { label: 'CLI & TUI', path: 'cli-tui' },
            { label: 'Masaüstü Uygulaması', path: 'desktop' },
            { label: 'Sürü', path: 'swarm' },
            { label: 'Eklentiler', path: 'extensions' },
            { label: 'Kıyaslamalar', path: 'benchmarks' },
            { label: 'Açık Standartlar', path: 'standards' },
          ]
        : [
            { label: 'Getting Started', path: 'getting-started' },
            { label: 'CLI & TUI', path: 'cli-tui' },
            { label: 'Desktop App', path: 'desktop' },
            { label: 'Swarm', path: 'swarm' },
            { label: 'Extensions', path: 'extensions' },
            { label: 'Benchmarks', path: 'benchmarks' },
            { label: 'Open Standards', path: 'standards' },
          ],
      ecosystem: [
        { label: 'ftooling.dev', href: portal, targetSelf: true },
        { label: 'Blog', href: blog, targetSelf: true },
        { label: 'fsecurity', href: 'https://github.com/ftooling/fsecurity' },
        { label: 'fmath', href: 'https://github.com/ftooling/fmath' },
        { label: 'freverse', href: 'https://github.com/ftooling/freverse' },
        { label: 'vertical-template', href: 'https://github.com/ftooling/vertical-template' },
      ],
      project: isTr
        ? [
            { label: 'GitHub', href: 'https://github.com/ftooling/fcode' },
            { label: 'Sürümler', href: 'https://github.com/ftooling/fcode/releases' },
            { label: 'Güvenlik', path: 'security' },
            { label: 'Gizlilik', path: 'privacy' },
            { label: 'Katkıda Bulunma', path: 'contributing' },
          ]
        : [
            { label: 'GitHub', href: 'https://github.com/ftooling/fcode' },
            { label: 'Releases', href: 'https://github.com/ftooling/fcode/releases' },
            { label: 'Security', path: 'security' },
            { label: 'Privacy', path: 'privacy' },
            { label: 'Contributing', path: 'contributing' },
          ],
      legal: isTr
        ? 'Yerel kodlama ajanı iskeleti · AGPL-3.0-or-later'
        : 'Native coding-agent harness · AGPL-3.0-or-later',
      copyright: 'Copyright (C) 2026 Furkan Köykıran',
    },
  }
}

export interface SurfaceFrame {
  src: string
  label: string
  alt: string
}

export interface SurfaceCardCopy {
  id: 'desktop' | 'terminal' | 'swarm' | 'verticals'
  name: string
  role: string
  meta: string
  accentName: string
  accentHex: string
  summary: string
  kind: 'frames' | 'video'
  frames: SurfaceFrame[]
  video?: {
    webm: string
    mp4: string
    still: string
    label: string
    alt: string
  }
  linkLabel: string
  linkPath: string
}

export interface SurfacesCopy {
  kicker: string
  title: string
  lead: string
  hint: string
  previewAria: string
  cards: SurfaceCardCopy[]
}

export interface EcosystemLogo {
  id:
    | 'rust'
    | 'sqlite'
    | 'tauri'
    | 'ratatui'
    | 'mcp'
    | 'acp'
    | 'lean4'
    | 'z3'
    | 'github'
    | 'cloudflare'
    | 'signpath'
    | 'openai'
    | 'anthropic'
    | 'gemini'
    | 'ollama'
  name: string
}

export interface EcosystemCopy {
  label: string
  kicker: string
  micro: string
  coreTitle: string
  infraTitle: string
  providersTitle: string
  providersNote: string
  signpathNote: string
  core: EcosystemLogo[]
  infra: EcosystemLogo[]
  providers: EcosystemLogo[]
}

export const SURFACES: Record<Locale, SurfacesCopy> = {
  en: {
    kicker: '01 / REAL SURFACES / HOVER TO PREVIEW',
    title: 'One daemon. Four surfaces. Real captures.',
    lead: 'Rest on any frame for a crisp still from v1.0.6. Hover or focus to play the real capture or step through real product screens. No mockups, no stock art, no autoplay audio.',
    hint: 'Hover or focus to preview. Reduced-motion and Save-Data keep the still.',
    previewAria: 'Preview the {{name}} surface',
    cards: [
      {
        id: 'desktop',
        name: 'Desktop',
        role: 'Tauri v2 desktop app',
        meta: 'Linux / macOS / Windows',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        summary:
          'Sessions, checks matrix, per-session notes, MCP presets, and automations in one native window.',
        kind: 'frames',
        frames: [
          {
            src: '/demo/card/desktop-sessions.webp',
            label: 'Sessions + checks matrix',
            alt: 'fcode Tauri v2 desktop app in dark theme showing a session workspace and checks matrix.',
          },
          {
            src: '/demo/card/desktop-notes.webp',
            label: 'Per-session notes',
            alt: 'fcode desktop inspector showing the Notes pane with saved per-session notes.',
          },
          {
            src: '/demo/card/desktop-mcp.webp',
            label: 'MCP tools + presets',
            alt: 'fcode desktop MCP page listing connected tools, native presets, and stdio servers.',
          },
          {
            src: '/demo/card/desktop-automations.webp',
            label: 'Automations',
            alt: 'fcode desktop Automations page with active routines and starter plans.',
          },
        ],
        linkLabel: 'Open fcode docs',
        linkPath: 'desktop',
      },
      {
        id: 'terminal',
        name: 'Terminal',
        role: 'Ratatui TUI',
        meta: 'CLI + TUI',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        summary:
          'A full-screen Ratatui client over the same daemon loop. The capture plays only after you point at it.',
        kind: 'video',
        frames: [
          {
            src: '/demo/card/tui-welcome.webp',
            label: 'Welcome capture',
            alt: 'fcode Ratatui terminal UI welcome screen showing version 1.0.6 and a session prompt.',
          },
        ],
        video: {
          webm: '/demo/tui-welcome.webm',
          mp4: '/demo/tui-welcome.mp4',
          still: '/demo/card/tui-welcome.webp',
          label: 'fcode Ratatui TUI welcome capture, 15 seconds',
          alt: 'Recorded fcode Ratatui terminal UI welcome screen from v1.0.6.',
        },
        linkLabel: 'Open fcode docs',
        linkPath: 'cli-tui',
      },
      {
        id: 'swarm',
        name: 'Swarm',
        role: 'Built-in /swarm',
        meta: 'planner / critic / worktrees',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        summary:
          'Mission Control shows the orchestrator, planner, critic, worktree workers, messages, and file locks.',
        kind: 'frames',
        frames: [
          {
            src: '/demo/card/swarm-mission.webp',
            label: 'Mission Control',
            alt: 'fcode desktop showing a native /swarm run with planner, critic, and worker status in Mission Control.',
          },
          {
            src: '/demo/card/swarm-agents.webp',
            label: 'Agents + file locks close-up',
            alt: 'Close-up of the fcode Mission Control panel showing agents, active workers, and file locks.',
          },
        ],
        linkLabel: 'Open fcode docs',
        linkPath: 'swarm',
      },
      {
        id: 'verticals',
        name: 'Verticals',
        role: 'Vertical Pack v2 panels',
        meta: 'fsecurity / fmath / freverse',
        accentName: 'Signal Amber',
        accentHex: '#F59E0B',
        summary:
          'Host-rendered declarative panels: topbar status ledger, sidebar, workbench table, and inspector.',
        kind: 'frames',
        frames: [
          {
            src: '/demo/card/verticals-pack.webp',
            label: 'Vertical Pack v2 workbench',
            alt: 'fcode desktop showing a Vertical Pack workbench with declarative release status, details, and checks panels.',
          },
          {
            src: '/demo/card/verticals-status.webp',
            label: 'Release Status close-up',
            alt: 'Close-up of the fcode Release Status status ledger panel with tests, review threads, and workspace locks.',
          },
        ],
        linkLabel: 'Open fcode docs',
        linkPath: 'extensions',
      },
    ],
  },
  tr: {
    kicker: '01 / GERÇEK YÜZEYLER / ÖNİZLEMEK İÇİN ÜZERİNE GELİN',
    title: 'Tek daemon. Dört yüzey. Gerçek kayıtlar.',
    lead: 'Herhangi bir karede v1.0.6 sürümünden keskin bir durağan görüntü sizi karşılar. Üzerine gelince ya da odaklanınca gerçek kayıt oynar veya gerçek ürün ekranları adım adım geçilir. Sahte arayüz yok, stok görsel yok, otomatik ses yok.',
    hint: 'Önizlemek için üzerine gelin ya da odaklanın. Hareketi azaltma ve Save-Data ayarları durağan görüntüyü korur.',
    previewAria: '{{name}} yüzeyini önizle',
    cards: [
      {
        id: 'desktop',
        name: 'Desktop',
        role: 'Tauri v2 masaüstü uygulaması',
        meta: 'Linux / macOS / Windows',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        summary:
          'Oturumlar, denetim matrisi, oturum başına notlar, MCP ön ayarları ve otomasyonlar tek yerel pencerede.',
        kind: 'frames',
        frames: [
          {
            src: '/demo/card/desktop-sessions.webp',
            label: 'Oturumlar + denetim matrisi',
            alt: 'fcode Tauri v2 masaüstü uygulaması koyu temada bir oturum çalışma alanı ve denetim matrisi gösteriyor.',
          },
          {
            src: '/demo/card/desktop-notes.webp',
            label: 'Oturum başına notlar',
            alt: 'fcode masaüstü denetçisi kaydedilmiş oturum notlarıyla Notes panelini gösteriyor.',
          },
          {
            src: '/demo/card/desktop-mcp.webp',
            label: 'MCP araçları + ön ayarlar',
            alt: 'fcode masaüstü MCP sayfası bağlı araçları, yerel ön ayarları ve stdio sunucularını listeliyor.',
          },
          {
            src: '/demo/card/desktop-automations.webp',
            label: 'Otomasyonlar',
            alt: 'fcode masaüstü Automations sayfası etkin rutinleri ve başlangıç planlarını gösteriyor.',
          },
        ],
        linkLabel: 'fcode dokümanlarını aç',
        linkPath: 'desktop',
      },
      {
        id: 'terminal',
        name: 'Terminal',
        role: 'Ratatui TUI',
        meta: 'CLI + TUI',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        summary:
          'Aynı daemon döngüsü üzerinde tam ekran bir Ratatui istemcisi. Kayıt yalnızca siz işaret ettikten sonra oynar.',
        kind: 'video',
        frames: [
          {
            src: '/demo/card/tui-welcome.webp',
            label: 'Karşılama kaydı',
            alt: 'fcode Ratatui terminal arayüzü karşılama ekranı 1.0.6 sürümünü ve oturum istemini gösteriyor.',
          },
        ],
        video: {
          webm: '/demo/tui-welcome.webm',
          mp4: '/demo/tui-welcome.mp4',
          still: '/demo/card/tui-welcome.webp',
          label: 'fcode Ratatui TUI karşılama kaydı, 15 saniye',
          alt: 'fcode Ratatui terminal arayüzü karşılama ekranının v1.0.6 kaydı.',
        },
        linkLabel: 'fcode dokümanlarını aç',
        linkPath: 'cli-tui',
      },
      {
        id: 'swarm',
        name: 'Swarm',
        role: 'Yerleşik /swarm',
        meta: 'planlayıcı / eleştirmen / worktree',
        accentName: 'Signal Red',
        accentHex: '#E5484D',
        summary:
          'Görev Kontrolü orkestratörü, planlayıcıyı, eleştirmeni, worktree çalışanlarını, mesajları ve dosya kilitlerini gösterir.',
        kind: 'frames',
        frames: [
          {
            src: '/demo/card/swarm-mission.webp',
            label: 'Görev Kontrolü',
            alt: 'fcode masaüstü Görev Kontrolü içinde planlayıcı, eleştirmen ve çalışan durumlarıyla yerel /swarm koşusunu gösteriyor.',
          },
          {
            src: '/demo/card/swarm-agents.webp',
            label: 'Ajanlar + dosya kilitleri yakın plan',
            alt: 'fcode Görev Kontrolü panelinin ajanları, etkin çalışanları ve dosya kilitlerini gösteren yakın plan.',
          },
        ],
        linkLabel: 'fcode dokümanlarını aç',
        linkPath: 'swarm',
      },
      {
        id: 'verticals',
        name: 'Verticals',
        role: 'Vertical Pack v2 panelleri',
        meta: 'fsecurity / fmath / freverse',
        accentName: 'Signal Amber',
        accentHex: '#F59E0B',
        summary:
          'Ana makinenin çizdiği bildirimsel paneller: üst çubuk durum defteri, kenar çubuğu, çalışma tezgahı tablosu ve denetçi.',
        kind: 'frames',
        frames: [
          {
            src: '/demo/card/verticals-pack.webp',
            label: 'Vertical Pack v2 çalışma tezgahı',
            alt: 'fcode masaüstü bildirimsel sürüm durumu, ayrıntı ve denetim panelleriyle bir Vertical Pack çalışma tezgahı gösteriyor.',
          },
          {
            src: '/demo/card/verticals-status.webp',
            label: 'Sürüm Durumu yakın plan',
            alt: 'fcode Release Status durum defteri panelinin testler, inceleme dizileri ve çalışma alanı kilitleriyle yakın planı.',
          },
        ],
        linkLabel: 'fcode dokümanlarını aç',
        linkPath: 'extensions',
      },
    ],
  },
}

export const ECOSYSTEM: Record<Locale, EcosystemCopy> = {
  en: {
    kicker: 'ECOSYSTEM',
    label: 'Built on & works with',
    micro: 'Built on open standards and native Rust. Connects to 330+ model providers.',
    coreTitle: 'Core & standards',
    infraTitle: 'Infrastructure & code signing',
    providersTitle: 'Supported providers',
    providersNote: 'Selectable via /connect; no provider is enabled by default.',
    signpathNote:
      'SignPath Foundation approved fcode for free open source code signing. Test signing is verified; production Authenticode activates once the HSM release certificate is issued.',
    core: [
      { id: 'rust', name: 'Rust' },
      { id: 'sqlite', name: 'SQLite' },
      { id: 'tauri', name: 'Tauri' },
      { id: 'ratatui', name: 'Ratatui' },
      { id: 'mcp', name: 'MCP' },
      { id: 'acp', name: 'ACP' },
      { id: 'lean4', name: 'Lean 4' },
      { id: 'z3', name: 'Z3' },
    ],
    infra: [
      { id: 'github', name: 'GitHub' },
      { id: 'cloudflare', name: 'Cloudflare' },
      { id: 'signpath', name: 'SignPath Foundation' },
    ],
    providers: [
      { id: 'openai', name: 'OpenAI' },
      { id: 'anthropic', name: 'Anthropic' },
      { id: 'gemini', name: 'Google Gemini / Vertex AI' },
      { id: 'ollama', name: 'Ollama' },
    ],
  },
  tr: {
    kicker: 'EKOSİSTEM',
    label: 'Üzerine kurulu ve birlikte çalıştığı',
    micro: 'Açık standartlar ve yerel Rust üzerine kurulu. 330+ model sağlayıcısına bağlanır.',
    coreTitle: 'Çekirdek ve standartlar',
    infraTitle: 'Altyapı ve kod imzalama',
    providersTitle: 'Desteklenen sağlayıcılar',
    providersNote: '/connect ile seçilir; hiçbir sağlayıcı varsayılan olarak açık değildir.',
    signpathNote:
      'SignPath Foundation, fcode uygulamasını ücretsiz açık kaynak kod imzalama için onayladı. Test imzalama doğrulandı; üretim Authenticode imzalama HSM sürüm sertifikası çıkınca etkinleşir.',
    core: [
      { id: 'rust', name: 'Rust' },
      { id: 'sqlite', name: 'SQLite' },
      { id: 'tauri', name: 'Tauri' },
      { id: 'ratatui', name: 'Ratatui' },
      { id: 'mcp', name: 'MCP' },
      { id: 'acp', name: 'ACP' },
      { id: 'lean4', name: 'Lean 4' },
      { id: 'z3', name: 'Z3' },
    ],
    infra: [
      { id: 'github', name: 'GitHub' },
      { id: 'cloudflare', name: 'Cloudflare' },
      { id: 'signpath', name: 'SignPath Foundation' },
    ],
    providers: [
      { id: 'openai', name: 'OpenAI' },
      { id: 'anthropic', name: 'Anthropic' },
      { id: 'gemini', name: 'Google Gemini / Vertex AI' },
      { id: 'ollama', name: 'Ollama' },
    ],
  },
}

export function docsHref(locale: Locale, path: string): string {
  return docsRoute(locale, path)
}
