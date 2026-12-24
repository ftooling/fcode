// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import type { Locale } from './index'

export interface FeatureCopy {
  title: string
  body: string
}

export interface ReleaseItemCopy {
  title: string
  body: string
}

export interface VerticalPackCopy {
  product: string
  name: string
  status: string
  role: string
  body: string
}

export interface StandardCopy {
  name: string
  detail: string
}

export interface HomeCopy {
  hero: {
    kicker: string
    titleLead: string
    titleAccent: string
    lead: string
    getStarted: string
    cliTui: string
    viewGithub: string
    latestRelease: string
    releaseNotes: string
    mascotAlt: string
    externalNewTab: string
  }
  engine: { kicker: string; title: string; lead: string }
  features: FeatureCopy[]
  release: { kicker: string; title: string; lead: string }
  releaseItems: ReleaseItemCopy[]
  install: {
    kicker: string
    title: string
    lead: string
    openRelease: string
    copy: string
    copied: string
    copyAriaPrefix: string
    binariesLabel: string
    binaries: string
    buildFromSource: string
    rowsLabel: { unix: string; windows: string; brew: string }
  }
  benchmarks: {
    kicker: string
    title: string
    lead: string
    columns: [string, string, string, string, string, string]
    note: string
    fullMethodology: string
    ciRun: string
  }
  verticals: {
    kicker: string
    title: string
    lead: string
    github: string
    releaseLabel: string
    items: VerticalPackCopy[]
  }
  standards: {
    kicker: string
    title: string
    lead: string
    stdLabel: string
    reference: string
    security: string
    items: StandardCopy[]
  }
  name: {
    kicker: string
    title: string
    lead: string
    mascotAlt: string
    badgeKicker: string
    badgeFacts: string
  }
}

export const BENCHMARK_ROWS = [
  { tool: 'fcode', ubuntu: '1.27 ms', windows: '30.92 ms', rss: '4.1 MiB', cold: '1.33 ms', size: '26.6 MB / 19.8 MB' },
  { tool: 'opencode', ubuntu: '105.09 ms', windows: '174.26 ms', rss: '89.1 MiB', cold: '103.21 ms', size: '270.5 MB / 272.6 MB' },
  { tool: 'claude', ubuntu: '11.66 ms', windows: '47.24 ms', rss: '40.8 MiB', cold: '11.46 ms', size: '326.4 MB / 328.5 MB' },
  { tool: 'codex', ubuntu: '42.10 ms', windows: '110.67 ms', rss: '49.7 MiB', cold: '42.40 ms', size: '0.0 MB / 0.0 MB' },
  { tool: 'gemini', ubuntu: '1665.54 ms', windows: '2424.75 ms', rss: '213.6 MiB', cold: '1661.34 ms', size: '0.0 MB / 0.0 MB' },
  { tool: 'aider', ubuntu: '823.50 ms', windows: '1202.65 ms', rss: '75.8 MiB', cold: '838.40 ms', size: '0.0 MB / 0.1 MB' },
] as const

export const INSTALL_COMMANDS = {
  unix: 'curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash',
  windows: 'irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex',
  brew: 'brew tap ftooling/tap && brew install fcode',
} as const

export const HOME_COPY: Record<Locale, HomeCopy> = {
  en: {
    hero: {
      kicker: 'FCODE / v1.0.6 / NATIVE RUST',
      titleLead: 'One daemon.',
      titleAccent: 'Every surface.',
      lead: 'fcode is a native Rust coding-agent harness. Human intent in, verified software change out: one event-sourced daemon behind a Ratatui terminal, a Tauri v2 desktop app, a CLI, MCP, ACP, and built-in /swarm.',
      getStarted: 'Get Started',
      cliTui: 'CLI & TUI',
      viewGithub: 'View on GitHub',
      latestRelease: 'Latest release',
      releaseNotes: 'Release notes',
      mascotAlt: 'fcode companion mascot',
      externalNewTab: 'opens in a new tab',
    },
    engine: {
      kicker: '02 / ARCHITECTURE',
      title: 'One engine, every front end.',
      lead: 'Most agents keep separate histories per surface. fcode keeps one append-only journal and projects it into every client.',
    },
    features: [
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
    ],
    release: {
      kicker: '03 / SHIPPED IN v1.0.6',
      title: 'Vertical substrate, notes, detached turns, locks.',
      lead: 'Every item below is implemented and tested in the v1.0.6 tree. Historical release notes stay in the changelog and releases feed.',
    },
    releaseItems: [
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
    ],
    install: {
      kicker: '04 / INSTALL',
      title: 'Install v1.0.6 and verify SHA256SUMS.txt.',
      lead: 'Release installers, archives, checksums, and the Windows NSIS desktop bundle are published on GitHub Releases.',
      openRelease: 'Open release',
      copy: 'Copy',
      copied: 'Copied',
      copyAriaPrefix: 'Copy',
      binariesLabel: 'Binaries:',
      binaries: 'fcode, fcode-daemon, fcode-tui, fcode-mcp, and the Tauri v2 desktop app.',
      buildFromSource: 'Build from source',
      rowsLabel: { unix: 'Linux / macOS', windows: 'Windows PowerShell', brew: 'Homebrew' },
    },
    benchmarks: {
      kicker: '05 / BENCHMARKS',
      title: 'Measured on CI runners, same job, same runner.',
      lead: 'v1.0.6 evidence from GitHub-hosted ubuntu-latest and windows-latest in one benchmark run against all installable CLI competitors.',
      columns: [
        'Tool',
        'Ubuntu --version warm',
        'Windows --version warm',
        'Ubuntu peak RSS',
        'Cold --version (Ubuntu)',
        'Binary (Ubuntu / Windows)',
      ],
      note: 'Internal engine metrics: daemon idle RSS 15.1 MiB (10 sessions 16.1 MiB), LINE#HASH 46,269 edits/s Ubuntu / 30,276 edits/s Windows, in-process MCP dispatch 0.42 ms, hybrid memory 2.72 ms, Hermes Harness-Bench 7/7 (100.0%) in 5.03 ms. Cells marked N/A mean the official package was not measured.',
      fullMethodology: 'Full methodology and tables',
      ciRun: 'CI run 51396888809',
    },
    verticals: {
      kicker: '06 / VERTICAL PACKS',
      title: 'Shipped verticals, honest boundaries.',
      lead: 'Vertical packs extend fcode with declarative panels, modes, and MCP bridges without bundling vertical code into the core binary.',
      github: 'GitHub',
      releaseLabel: 'Release v0.1.0',
      items: [
        {
          product: 'fsecurity',
          name: 'fsecurity',
          status: 'Preview · v0.1.0',
          role: 'Fail-closed security audit vertical',
          body: 'Scope Guard, redacted evidence ledger, SARIF 2.1.0 export, and /sec-audit plus /hack modes. v0.1.0 publishes a Linux x86_64 tarball with SHA256SUMS.txt; other platforms build from source.',
        },
        {
          product: 'fmath',
          name: 'fmath',
          status: 'Preview · v0.1.0',
          role: 'Proof-carrying exact math vertical',
          body: 'Exact rationals, rational-function equivalence with counterexamples, and a Lean 4 sorry-rejecting QED gate. v0.1.0 publishes Linux fmath, fmath-mcp, the plugin bundle, and SHA256SUMS.txt; other platforms build from source.',
        },
        {
          product: 'freverse',
          name: 'freverse',
          status: 'Preview · v0.1.0',
          role: 'Tear down, rebuild with proof',
          body: 'v0.1.0 publishes a Linux x86_64 tarball with SHA256SUMS.txt; other platforms build from source. The pack targets root-cause rebuild workflows with evidence-first verification.',
        },
        {
          product: 'vertical-template',
          name: 'vertical-template',
          status: 'Source · v0.1.0',
          role: 'Reusable Vertical Pack v2 scaffold',
          body: 'Vertical Pack manifest v2, declarative UI panels, rmcp 3.14 stdio MCP server with SHA-256 schema lock, and pinned CI, cargo-deny, and hygiene gates. v0.1.0 is a source release with no binary assets.',
        },
      ],
    },
    standards: {
      kicker: '07 / OPEN STANDARDS',
      title: 'Protocols fcode does not own, pinned in the tree.',
      lead: 'Exact protocol and crate versions come from the lockfile and negotiation code, so every claim can be checked against source.',
      stdLabel: 'STD',
      reference: 'Open Standards reference',
      security: 'Security model',
      items: [
        {
          name: 'MCP 2026-07-28',
          detail: 'Server over stdio with SHA-256 locked tool schemas; per-session external client over stdio, Streamable HTTP, and SSE. Pinned rmcp 3.14.0.',
        },
        {
          name: 'ACP v1 and v2',
          detail: 'fcode acp --protocol 1|2 with real engine sessions, per-session journal, cooperative cancellation.',
        },
        {
          name: 'Provider wire formats',
          detail: 'OpenAI chat completions, OpenAI Responses, Anthropic Messages, Gemini generateContent, Vertex AI generateContent with pure-Rust ADC/OAuth2.',
        },
        {
          name: 'OpenTelemetry GenAI',
          detail: 'gen_ai.chat spans with local SQLite TelemetryStore; OTLP export opt-in and off by default; prompt capture separately opt-in.',
        },
        {
          name: 'SQLite WAL + FTS5 + sqlite-vec',
          detail: 'Append-only journal, frozen memory snapshots, one writer lock per journal, 384-dimensional vectors with RRF k=60.',
        },
      ],
    },
    name: {
      kicker: '08 / ABOUT THE NAME',
      title: 'fcode everywhere it counts.',
      lead: 'The formal name is fcode: binaries, packages, URLs, search, and install commands. The wordmark also has a playful reveal on hover or focus. The playful spelling never appears in commands or package IDs.',
      mascotAlt: 'fcode companion mascot',
      badgeKicker: 'NATIVE RUST HARNESS',
      badgeFacts: 'CLI · Ratatui TUI · Tauri v2 Desktop · MCP · ACP · /swarm · 330 providers',
    },
  },
  tr: {
    hero: {
      kicker: 'FCODE / v1.0.6 / YEREL RUST',
      titleLead: 'Tek daemon.',
      titleAccent: 'Her yüzey.',
      lead: 'fcode yerel Rust ile yazılmış bir kodlama ajanı iskeletidir. İnsan niyeti girer, doğrulanmış yazılım değişikliği çıkar: Ratatui terminali, Tauri v2 masaüstü uygulaması, CLI, MCP, ACP ve yerleşik /swarm arkasında tek olay kaynaklı bir daemon.',
      getStarted: 'Başla',
      cliTui: 'CLI & TUI',
      viewGithub: 'GitHub üzerinde gör',
      latestRelease: 'Son sürüm',
      releaseNotes: 'Sürüm notları',
      mascotAlt: 'fcode eşlik maskotu',
      externalNewTab: 'yeni sekmede açılır',
    },
    engine: {
      kicker: '02 / MİMARİ',
      title: 'Tek motor, her ön yüz.',
      lead: 'Çoğu ajan her yüzey için ayrı geçmiş tutar. fcode tek bir yalnızca ekleme yapılan günlük tutar ve bunu her istemciye yansıtır.',
    },
    features: [
      {
        title: 'Tek olay kaynaklı motor',
        body: 'Daemon tarafından sahiplenilen tek SQLite WAL günlüğü. CLI, Ratatui TUI, Tauri v2 Desktop, ACP ve MCP istemcileri aynı oturum durumunu yeniden oynatır; ikinci bir geçmiş yoktur.',
      },
      {
        title: 'Sıfır ayarlı açılış, 330 sağlayıcı',
        body: 'Mevcut ortam anahtarları ve yerel OpenAI uyumlu sunucular ilk açılışta kaydolur. /connect 330 katalog sağlayıcısını arar. Her rota açıktır ve listede olmayan model HTTP isteği kurulmadan ModelNotAllowed ile başarısız olur.',
      },
      {
        title: 'Yerleşik /swarm',
        body: 'Orkestratör, planlayıcı, farklı ailelerden eleştirmen ve worktree çalışanları birinci sınıf günlüklenen oturumlar olarak çalışır. Mantıksal dosya kilidi veri yolu çakışan yazımları yakalar ve eleştirmen vetosu çalışanları durdurur.',
      },
      {
        title: 'Yalnızca Rust çalışma zamanı',
        body: 'Python, LiteLLM, Node veya Electron yok. jiff, rmcp, gix, ratatui 0.30, SQLite ve Tauri v2 tek Cargo çalışma alanında; statik sürüm ikilileriyle birlikte.',
      },
    ],
    release: {
      kicker: '03 / v1.0.6 İLE GELENLER',
      title: 'Dikey altyapı, notlar, ayrık turlar, kilitler.',
      lead: 'Aşağıdaki her madde v1.0.6 ağacında uygulanmış ve test edilmiştir. Geçmiş sürüm notları değişiklik günlüğünde ve sürüm akışında kalır.',
    },
    releaseItems: [
      {
        title: 'Vertical Pack v2 + Bildirimsel UI panelleri',
        body: 'Manifest v2, sınırlı schema_version=1 JSON içinden [vertical], eğik çizgi komutları [[modes]] ve ana makinenin çizdiği [[ui_panels]] öğelerini sidebar, inspector, topbar_badge ve workbench_tab alanlarına ekler.',
      },
      {
        title: 'Oturum Notları',
        body: 'SQLite session_notes (şema v5, zincirleme silme), CLI fcode notes list|add|delete|export, TUI /note ve /notes, Desktop Inspector Notes ve Markdown transkript dışa aktarma.',
      },
      {
        title: 'Ayrık daemon turları',
        body: 'İstemler daemon sahipliğindeki görevlerde çalışır ve istemci bağlantısı kopsa da sürer. async: true, tur durum uç noktası ve günlük/SSE yeniden oynatma yeniden bağlanınca sonuçları kurtarır.',
      },
      {
        title: 'Çalışma alanı değişiklik kilitleri + SIGKILL kurtarma',
        body: 'Dosya yazımları, düzenlemeler, silmeler ve değiştirici git komutları kanonik git worktree kökü başına sınırlı kuyrukla sıraya alınır; yapılandırılmış workspace_lock_busy hataları ve SIGKILL sonrası bırakılan işletim sistemi danışma kilitleri vardır.',
      },
      {
        title: 'MCP köprüsü oturum cwd',
        body: 'Dikey MCP köprüleri kanonik oturum çalışma alanı cwd değerini devralır. Panel MCP kaynakları onay gerektiren oturumlarda güven ister ve config ya da veri dizinlerini reddeder.',
      },
      {
        title: 'İmzalama durumu',
        body: 'SignPath Foundation fcode uygulamasını onayladı. Test imzalama CI doğrulandı ve etkin; üretim Authenticode imzalama HSM sürüm sertifikası çıkınca açılır. O zamana kadar sürümler SHA256SUMS.txt ile doğrulanır.',
      },
    ],
    install: {
      kicker: '04 / KURULUM',
      title: 'v1.0.6 sürümünü kurun ve SHA256SUMS.txt dosyasını doğrulayın.',
      lead: 'Sürüm kurulum dosyaları, arşivler, sağlama toplamları ve Windows NSIS masaüstü paketi GitHub Sürümler sayfasında yayımlanır.',
      openRelease: 'Sürümü aç',
      copy: 'Kopyala',
      copied: 'Kopyalandı',
      copyAriaPrefix: 'Kopyala:',
      binariesLabel: 'İkililer:',
      binaries: 'fcode, fcode-daemon, fcode-tui, fcode-mcp ve Tauri v2 masaüstü uygulaması.',
      buildFromSource: 'Kaynaktan derle',
      rowsLabel: { unix: 'Linux / macOS', windows: 'Windows PowerShell', brew: 'Homebrew' },
    },
    benchmarks: {
      kicker: '05 / KIYASLAMALAR',
      title: 'CI çalıştırıcılarında, aynı işte, aynı çalıştırıcıda ölçüldü.',
      lead: 'GitHub üzerinde barındırılan ubuntu-latest ve windows-latest çalıştırıcılarında tek kıyaslama koşusunda kurulabilen tüm CLI rakiplerine karşı v1.0.6 kanıtı.',
      columns: [
        'Araç',
        'Ubuntu --version sıcak',
        'Windows --version sıcak',
        'Ubuntu tepe RSS',
        'Soğuk --version (Ubuntu)',
        'İkili (Ubuntu / Windows)',
      ],
      note: 'İç motor metrikleri: daemon boşta RSS 15.1 MiB (10 oturum 16.1 MiB), LINE#HASH Ubuntu 46,269 düzenleme/sn / Windows 30,276 düzenleme/sn, süreç içi MCP gönderimi 0.42 ms, karma bellek 2.72 ms, Hermes Harness-Bench 7/7 (100.0%) 5.03 ms içinde. N/A işaretli hücreler resmi paketin ölçülmediği anlamına gelir.',
      fullMethodology: 'Tam yöntem ve tablolar',
      ciRun: 'CI koşusu 51396888809',
    },
    verticals: {
      kicker: '06 / DİKEY PAKETLER',
      title: 'Yayımlanan dikeyler, dürüst sınırlar.',
      lead: 'Dikey paketler fcode uygulamasını bildirimsel paneller, modlar ve MCP köprüleriyle genişletir; dikey kod çekirdek ikiliye gömülmez.',
      github: 'GitHub',
      releaseLabel: 'Sürüm v0.1.0',
      items: [
        {
          product: 'fsecurity',
          name: 'fsecurity',
          status: 'Önizleme · v0.1.0',
          role: 'Kapalı kalan güvenlik denetimi dikeyi',
          body: 'Scope Guard, redakte edilmiş kanıt defteri, SARIF 2.1.0 dışa aktarma ve /sec-audit ile /hack modları. v0.1.0, SHA256SUMS.txt içeren bir Linux x86_64 tar arşivi yayımlar; diğer platformlar kaynaktan derlenir.',
        },
        {
          product: 'fmath',
          name: 'fmath',
          status: 'Önizleme · v0.1.0',
          role: 'Kanıt taşıyan kesin matematik dikeyi',
          body: 'Kesin rasyoneller, karşı örneklerle rasyonel fonksiyon denkliği ve Lean 4 sorry reddeden QED kapısı. v0.1.0 Linux fmath, fmath-mcp, eklenti paketi ve SHA256SUMS.txt yayımlar; diğer platformlar kaynaktan derlenir.',
        },
        {
          product: 'freverse',
          name: 'freverse',
          status: 'Önizleme · v0.1.0',
          role: 'Sök, kanıtla yeniden kur',
          body: 'v0.1.0, SHA256SUMS.txt içeren bir Linux x86_64 tar arşivi yayımlar; diğer platformlar kaynaktan derlenir. Paket, kanıt öncelikli doğrulamayla kök neden yeniden kurma iş akışlarını hedefler.',
        },
        {
          product: 'vertical-template',
          name: 'vertical-template',
          status: 'Kaynak · v0.1.0',
          role: 'Yeniden kullanılabilir Vertical Pack v2 iskeleti',
          body: 'Vertical Pack manifest v2, bildirimsel UI panelleri, SHA-256 şema kilidi içeren rmcp 3.14 stdio MCP sunucusu ve sabitlenmiş CI, cargo-deny ve hijyen kapıları. v0.1.0 ikili varlık içermeyen bir kaynak sürümüdür.',
        },
      ],
    },
    standards: {
      kicker: '07 / AÇIK STANDARTLAR',
      title: 'fcode sahiplenmediği protokolleri ağaçta sabitler.',
      lead: 'Kesin protokol ve crate sürümleri kilit dosyasından ve anlaşma kodundan gelir; böylece her iddia kaynakla denetlenebilir.',
      stdLabel: 'STD',
      reference: 'Açık Standartlar başvurusu',
      security: 'Güvenlik modeli',
      items: [
        {
          name: 'MCP 2026-07-28',
          detail: 'SHA-256 kilitli araç şemalarıyla stdio üzerinden sunucu; stdio, Streamable HTTP ve SSE üzerinden oturum başına dış istemci. Sabit rmcp 3.14.0.',
        },
        {
          name: 'ACP v1 ve v2',
          detail: 'fcode acp --protocol 1|2, gerçek motor oturumları, oturum başına günlük ve işbirlikçi iptal ile.',
        },
        {
          name: 'Sağlayıcı tel biçimleri',
          detail: 'OpenAI chat completions, OpenAI Responses, Anthropic Messages, Gemini generateContent ve saf Rust ADC/OAuth2 ile Vertex AI generateContent.',
        },
        {
          name: 'OpenTelemetry GenAI',
          detail: 'Yerel SQLite TelemetryStore ile gen_ai.chat aralıkları; OTLP dışa aktarma isteğe bağlı ve varsayılan kapalı; istem yakalama ayrıca isteğe bağlı.',
        },
        {
          name: 'SQLite WAL + FTS5 + sqlite-vec',
          detail: 'Yalnızca ekleme yapılan günlük, dondurulmuş bellek anlık görüntüleri, günlük başına tek yazıcı kilidi ve RRF k=60 ile 384 boyutlu vektörler.',
        },
      ],
    },
    name: {
      kicker: '08 / ADI HAKKINDA',
      title: 'Önemli olan her yerde fcode.',
      lead: 'Resmi ad fcode: ikililer, paketler, URL adresleri, arama ve kurulum komutları. Kelime markası ayrıca üzerine gelince ya da odaklanınca oyuncu bir açığa çıkarma sunar. Oyuncu yazım komutlarda veya paket kimliklerinde asla görünmez.',
      mascotAlt: 'fcode eşlik maskotu',
      badgeKicker: 'YEREL RUST İSKELET',
      badgeFacts: 'CLI · Ratatui TUI · Tauri v2 Desktop · MCP · ACP · /swarm · 330 sağlayıcı',
    },
  },
}
