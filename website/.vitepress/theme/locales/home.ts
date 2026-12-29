// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import type { Locale } from './index'

export interface HomeBlockCopy {
  id: string
  title: string
  body: string
  linkLabel: string
  linkPath: string
  image?: string
  darkImage?: string
  lightImage?: string
  alt: string
  width: number
  height: number
}

export interface HomeLinkCopy {
  label: string
  href: string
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
    installLabel: string
    osUnix: string
    osWindows: string
    releaseNotes: string
    mascotAlt: string
    externalNewTab: string
  }
  explorer: { kicker: string; title: string; lead: string }
  blocks: HomeBlockCopy[]
  speed: {
    title: string
    body: string
    benchmarks: string
    source: string
  }
  addons: {
    label: string
    items: HomeLinkCopy[]
  }
  next: {
    label: string
    ariaLabel: string
    gettingStarted: string
    github: string
    releases: string
  }
  install: {
    copy: string
    copied: string
    copyAriaPrefix: string
    rowsLabel: { unix: string; windows: string }
  }
}

export const INSTALL_COMMANDS = {
  unix: 'curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash',
  windows: 'irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex',
} as const

export const HOME_COPY: Record<Locale, HomeCopy> = {
  en: {
    hero: {
      kicker: 'OPEN SOURCE CODING AGENT / RUST / LOCAL-FIRST',
      titleLead: 'One daemon.',
      titleAccent: 'Every surface.',
      lead: 'An open source coding agent written in Rust, with one local daemon shared by the terminal, desktop app, CLI, and editor clients.',
      getStarted: 'Read the docs',
      cliTui: 'CLI & TUI',
      viewGithub: 'GitHub',
      latestRelease: 'Latest release',
      installLabel: 'Choose install command',
      osUnix: 'macOS / Linux',
      osWindows: 'Windows',
      releaseNotes: 'Release notes',
      mascotAlt: 'fcode companion mascot',
      externalNewTab: 'opens in a new tab',
    },
    explorer: {
      kicker: 'COMMAND EXPLORER',
      title: 'Run the commands. Read the output.',
      lead: 'Switch tabs, copy a command, or replay the sequence.',
    },
    blocks: [
      {
        id: 'session',
        title: 'One session, terminal and desktop.',
        body: 'Start in the terminal and continue in the desktop app. Both show the same session.',
        linkLabel: 'Desktop app',
        linkPath: 'desktop',
        darkImage: '/diagrams/architecture-dark.svg',
        lightImage: '/diagrams/architecture-light.svg',
        alt: 'Diagram: CLI, TUI, and Desktop share one fcode-daemon and SQLite journal over loopback HTTP and SSE; MCP and ACP run as separate stdio processes.',
        width: 1120,
        height: 780,
      },
      {
        id: 'edits',
        title: 'Edits you can refuse or undo.',
        body: 'An edit is refused when the lines changed since fcode read them, and /undo brings the old state back.',
        linkLabel: 'CLI & TUI',
        linkPath: 'cli-tui',
        image: '/demo/card/desktop-sessions.webp',
        alt: 'fcode desktop app showing a session workspace, transcript, sidebar, and checks matrix.',
        width: 720,
        height: 450,
      },
      {
        id: 'sandbox',
        title: 'Commands run in a sandbox.',
        body: 'Landlock on Linux, Seatbelt on macOS, AppContainer on Windows; if the sandbox cannot start, the command does not run (remote WSL and SSH sessions have no sandbox yet).',
        linkLabel: 'Security model',
        linkPath: 'security',
        darkImage: '/diagrams/tool-call-path-dark.svg',
        lightImage: '/diagrams/tool-call-path-light.svg',
        alt: 'Diagram titled Five steps of every tool call: write-ahead claim, approval, role and plugin checks, policy and sandbox, and journal outcome. Model output is untrusted; what cannot be checked is refused.',
        width: 1120,
        height: 760,
      },
      {
        id: 'models',
        title: 'Local models or your own key.',
        body: 'Use Ollama, LM Studio, llama.cpp, or vLLM locally, or connect a provider from /connect with your own key. Providers fcode cannot talk to yet are marked there.',
        linkLabel: 'Providers',
        linkPath: 'providers',
        image: '/demo/desktop-settings.webp',
        alt: 'fcode desktop Settings hub with sections for providers, models, MCP, plugins, skills, connectors, automations, telemetry, updates, shortcuts, and about.',
        width: 1440,
        height: 900,
      },
    ],
    speed: {
      title: 'Small and fast.',
      body: 'fcode --version answers in 1.27 ms on Ubuntu, and the idle daemon uses 15.1 MiB.',
      benchmarks: 'Benchmarks page',
      source: 'Source: results.json',
    },
    addons: {
      label: 'Add-ons:',
      items: [
        { label: 'fsecurity', href: 'https://github.com/ftooling/fsecurity' },
        { label: 'fmath', href: 'https://github.com/ftooling/fmath' },
        { label: 'freverse', href: 'https://github.com/ftooling/freverse' },
      ],
    },
    next: {
      label: 'Next:',
      ariaLabel: 'Next links',
      gettingStarted: 'Getting started',
      github: 'GitHub',
      releases: 'Releases',
    },
    install: {
      copy: 'Copy',
      copied: 'Copied',
      copyAriaPrefix: 'Copy',
      rowsLabel: { unix: 'macOS / Linux', windows: 'Windows' },
    },
  },
  tr: {
    hero: {
      kicker: 'AÇIK KAYNAK KODLAMA AJANI / RUST / YEREL ÖNCELİKLİ',
      titleLead: 'Tek daemon.',
      titleAccent: 'Her yüzey.',
      lead: 'Rust ile yazılmış açık kaynak kodlama ajanı: tek yerel daemon terminal, masaüstü uygulaması, CLI ve editör istemcileri tarafından paylaşılır.',
      getStarted: 'Belgeleri oku',
      cliTui: 'CLI & TUI',
      viewGithub: 'GitHub',
      latestRelease: 'Güncel sürüm',
      installLabel: 'Kurulum komutunu seç',
      osUnix: 'macOS / Linux',
      osWindows: 'Windows',
      releaseNotes: 'Sürüm notları',
      mascotAlt: 'fcode eşlik maskotu',
      externalNewTab: 'yeni sekmede açılır',
    },
    explorer: {
      kicker: 'KOMUT GEZGİNİ',
      title: 'Komutları çalıştır. Çıktıyı oku.',
      lead: 'Sekmeler arasında geçin, komutu kopyalayın ya da diziyi tekrar oynatın.',
    },
    blocks: [
      {
        id: 'session',
        title: 'Tek oturum, terminal ve masaüstü.',
        body: 'Terminalde başlayın, masaüstü uygulamasında devam edin. İkisi de aynı oturumu gösterir.',
        linkLabel: 'Masaüstü uygulaması',
        linkPath: 'desktop',
        darkImage: '/diagrams/architecture-dark-tr.svg',
        lightImage: '/diagrams/architecture-light-tr.svg',
        alt: 'Tek daemon, beş kullanım yolu başlıklı fcode mimarisi diyagramı: CLI, TUI ve Masaüstü loopback HTTP ve SSE üzerinden fcode-daemon’a bağlanır; daemon fcode.sqlite3 SQLite WAL günlüğünün tek yazarıdır. MCP ve ACP stdio üzerinden ayrı süreçler olarak çalışır: MCP fcode-tools politika motorunu ve şema kilidini paylaşır, ACP kendi SessionEngine’i ve fcode-acp.sqlite3 günlüğüyle çalışır.',
        width: 1120,
        height: 780,
      },
      {
        id: 'edits',
        title: 'Reddedilebilen veya geri alınabilen düzenlemeler.',
        body: 'fcode satırları okuduktan sonra satırlar değiştiyse düzenleme reddedilir; /undo eski durumu geri getirir.',
        linkLabel: 'CLI & TUI',
        linkPath: 'cli-tui',
        image: '/demo/card/desktop-sessions.webp',
        alt: 'fcode masaüstü uygulaması koyu temada oturum çalışma alanı, transkript, kenar çubuğu ve denetim matrisi gösteriyor.',
        width: 720,
        height: 450,
      },
      {
        id: 'sandbox',
        title: 'Komutlar sandbox içinde çalışır.',
        body: 'Linux’ta Landlock, macOS’ta Seatbelt, Windows’ta AppContainer; sandbox başlatılamazsa komut çalışmaz (uzak WSL ve SSH oturumlarında henüz sandbox yok).',
        linkLabel: 'Güvenlik modeli',
        linkPath: 'security',
        darkImage: '/diagrams/tool-call-path-dark-tr.svg',
        lightImage: '/diagrams/tool-call-path-light-tr.svg',
        alt: 'Her araç çağrısında olan beş adım diyagramı: önce kayıt, onay, rol, mod ve eklenti kontrolleri, politika ve sandbox, sonuç günlüğe. Model çıktısına güvenilmez; kontrol edilemeyen istek reddedilir.',
        width: 1120,
        height: 760,
      },
      {
        id: 'models',
        title: 'Yerel modeller veya kendi anahtarınız.',
        body: 'Ollama, LM Studio, llama.cpp ya da vLLM ile yerel modeller kullanın veya /connect listesinden bir sağlayıcıya kendi anahtarınızla bağlanın. fcode’un henüz konuşamadığı sağlayıcılar orada işaretlenir.',
        linkLabel: 'Sağlayıcılar',
        linkPath: 'providers',
        image: '/demo/desktop-settings.webp',
        alt: 'fcode masaüstü Ayarlar merkezi sağlayıcı, model, MCP, eklenti, yetenek, bağlayıcı, otomasyon, telemetri, güncelleme, kısayol ve hakkında bölümlerini gösteriyor.',
        width: 1440,
        height: 900,
      },
    ],
    speed: {
      title: 'Küçük ve hızlı.',
      body: 'fcode --version Ubuntu’da 1.27 ms yanıt verir, boşta bekleyen daemon 15.1 MiB kullanır.',
      benchmarks: 'Kıyaslamalar sayfası',
      source: 'Kaynak: results.json',
    },
    addons: {
      label: 'Ek paketler:',
      items: [
        { label: 'fsecurity', href: 'https://github.com/ftooling/fsecurity' },
        { label: 'fmath', href: 'https://github.com/ftooling/fmath' },
        { label: 'freverse', href: 'https://github.com/ftooling/freverse' },
      ],
    },
    next: {
      label: 'Sonraki:',
      ariaLabel: 'Sonraki bağlantılar',
      gettingStarted: 'Başlangıç',
      github: 'GitHub',
      releases: 'Sürümler',
    },
    install: {
      copy: 'Kopyala',
      copied: 'Kopyalandı',
      copyAriaPrefix: 'Kopyala:',
      rowsLabel: { unix: 'macOS / Linux', windows: 'Windows' },
    },
  },
}
