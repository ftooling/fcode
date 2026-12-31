// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import type { Locale } from './index'

export type HomeBlockId = 'session' | 'edits' | 'sandbox' | 'models'

export interface HomeBlockCopy {
  id: HomeBlockId
  title: string
  body: string
  linkLabel: string
  linkPath: string
}

export interface HomeEditCopy {
  windowTitle: string
  ariaLabel: string
  sawLabel: string
  sawLine: string
  fileLabel: string
  fileLine: string
  resultLabel: string
  result: string
  undoLabel: string
  undoLine: string
}

export interface HomeSandboxRow {
  id: 'project' | 'ssh' | 'tools'
  label: string
  state: string
  tone: 'allow' | 'block'
}

export interface HomeSpeedMetric {
  value: string
  caption: string
}

export interface HomeAddonCopy {
  name: string
  description: string
  href: string
}

export interface HomeCopy {
  hero: {
    title: string
    lead: string
    getStarted: string
    viewGithub: string
    latestRelease: string
    installLabel: string
    osUnix: string
    osWindows: string
    releaseNotes: string
    mascotAlt: string
    externalNewTab: string
    mediaLabel: string
    mediaAlt: string
    pauseVideo: string
    playVideo: string
  }
  blocks: HomeBlockCopy[]
  session: {
    terminalTitle: string
    terminalAlt: string
    desktopTitle: string
    desktopDarkAlt: string
    desktopLightAlt: string
  }
  edit: HomeEditCopy
  sandbox: {
    windowTitle: string
    ariaLabel: string
    rows: HomeSandboxRow[]
  }
  models: {
    windowTitle: string
    ariaLabel: string
    names: string[]
  }
  speed: {
    title: string
    metrics: HomeSpeedMetric[]
    benchmarks: string
    source: string
  }
  addons: {
    label: string
    items: HomeAddonCopy[]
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
    tryLabel: string
    rowsLabel: { unix: string; windows: string; npm: string; brew: string; scoop: string }
  }
}

export const INSTALL_COMMANDS = {
  unix: 'curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash',
  windows: 'irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex',
  npm: 'npm install -g @ftooling/fcode',
  brew: 'brew install ftooling/tap/fcode',
  scoop: 'scoop bucket add fcode https://github.com/ftooling/scoop-bucket; scoop install fcode',
  try: 'npx @ftooling/fcode',
} as const

export const HOME_COPY: Record<Locale, HomeCopy> = {
  en: {
    hero: {
      title: 'The coding agent that lives on your computer.',
      lead: 'Open source, written in Rust. Use it in your terminal or as a desktop app.',
      getStarted: 'Get started',
      viewGithub: 'GitHub',
      latestRelease: 'Latest release',
      installLabel: 'Choose install command',
      osUnix: 'macOS / Linux',
      osWindows: 'Windows',
      releaseNotes: 'Release notes',
      mascotAlt: 'fcode companion mascot',
      externalNewTab: 'opens in a new tab',
      mediaLabel: 'Historical terminal capture from fcode v1.0.7-rc.2',
      mediaAlt: 'Historical fcode terminal capture from v1.0.7-rc.2 showing the welcome screen and a session prompt.',
      pauseVideo: 'Pause video',
      playVideo: 'Play video',
    },
    blocks: [
      {
        id: 'session',
        title: 'Start in the terminal. Finish on the desktop.',
        body: 'Both show the same session, so you can switch whenever you want.',
        linkLabel: 'Desktop app',
        linkPath: 'desktop',
      },
      {
        id: 'edits',
        title: "It can't write over a line you just changed.",
        body: 'This holds for line edits. fcode checks the line number and hash before writing, and /undo restores the last change.',
        linkLabel: 'CLI & TUI',
        linkPath: 'cli-tui',
      },
      {
        id: 'sandbox',
        title: 'Commands run in a sandbox.',
        body: 'This holds for local sessions: Landlock on Linux, Seatbelt on macOS, AppContainer on Windows. If the sandbox cannot start, the command does not run, and remote WSL and SSH sessions have no sandbox yet.',
        linkLabel: 'Security model',
        linkPath: 'security',
      },
      {
        id: 'models',
        title: 'Use the model you like.',
        body: 'Run Ollama, LM Studio, llama.cpp, or vLLM locally, or connect Anthropic, OpenAI, or Gemini with your own key.',
        linkLabel: 'Providers',
        linkPath: 'providers',
      },
    ],
    session: {
      terminalTitle: 'terminal',
      terminalAlt: 'Historical fcode terminal capture from v1.0.7-rc.2 showing the welcome screen and a session prompt.',
      desktopTitle: 'desktop',
      desktopDarkAlt: 'fcode desktop app in dark theme showing a session in acme-api that adds a Retry-After header with a file edit diff and passing tests.',
      desktopLightAlt: 'fcode desktop app in light theme showing a session in acme-api that adds a Retry-After header with a file edit diff and passing tests.',
    },
    edit: {
      windowTitle: 'edit check',
      ariaLabel: 'Terminal example: a stale line anchor is refused, then /undo restores the file.',
      sawLabel: 'agent saw',
      sawLine: '12#173e4451| let retries = 3;',
      fileLabel: 'file has',
      fileLine: '12#a81c1972| let retries = 5;',
      resultLabel: 'result',
      result: 'stale anchor',
      undoLabel: 'undo',
      undoLine: '/undo',
    },
    sandbox: {
      windowTitle: 'sandbox',
      ariaLabel: 'Sandbox access for local sessions.',
      rows: [
        { id: 'project', label: 'your project', state: 'allowed', tone: 'allow' },
        { id: 'ssh', label: '~/.ssh', state: 'blocked', tone: 'block' },
        { id: 'tools', label: 'tools of the system', state: 'allowed', tone: 'allow' },
      ],
    },
    models: {
      windowTitle: 'providers',
      ariaLabel: 'Supported model providers.',
      names: ['Ollama', 'LM Studio', 'llama.cpp', 'vLLM', 'Anthropic', 'OpenAI', 'Gemini'],
    },
    speed: {
      title: 'Small and fast.',
      metrics: [
        { value: '1.27 ms', caption: 'fcode --version on Ubuntu' },
        { value: '15.1 MiB', caption: 'idle daemon memory' },
      ],
      benchmarks: 'Benchmarks page',
      source: 'Source: results.json',
    },
    addons: {
      label: 'Add-ons',
      items: [
        {
          name: 'fsecurity',
          description: 'Scope-bound security audits with SARIF reports.',
          href: 'https://github.com/ftooling/fsecurity',
        },
        {
          name: 'fmath',
          description: 'Exact math and Lean 4 proof checks.',
          href: 'https://github.com/ftooling/fmath',
        },
        {
          name: 'freverse',
          description: 'Static analysis for ELF, PE, and Mach-O binaries.',
          href: 'https://github.com/ftooling/freverse',
        },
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
      tryLabel: 'Try it',
      rowsLabel: { unix: 'macOS / Linux', windows: 'Windows', npm: 'npm', brew: 'brew', scoop: 'scoop' },
    },
  },
  tr: {
    hero: {
      title: 'Bilgisayarında yaşayan kodlama ajanı.',
      lead: 'Açık kaynak, Rust ile yazıldı. Terminalde ya da masaüstü uygulamasında kullan.',
      getStarted: 'Başla',
      viewGithub: 'GitHub',
      latestRelease: 'Güncel sürüm',
      installLabel: 'Kurulum komutunu seç',
      osUnix: 'macOS / Linux',
      osWindows: 'Windows',
      releaseNotes: 'Sürüm notları',
      mascotAlt: 'fcode eşlik maskotu',
      externalNewTab: 'yeni sekmede açılır',
      mediaLabel: 'fcode v1.0.7-rc.2 tarihsel terminal kaydı',
      mediaAlt: 'fcode v1.0.7-rc.2 tarihsel terminal kaydı; karşılama ekranını ve oturum istemini gösteriyor.',
      pauseVideo: 'Videoyu duraklat',
      playVideo: 'Videoyu oynat',
    },
    blocks: [
      {
        id: 'session',
        title: 'Terminalde başla, masaüstünde bitir.',
        body: 'İkisi de aynı oturumu gösterir; istediğin an geçiş yapabilirsin.',
        linkLabel: 'Masaüstü uygulaması',
        linkPath: 'desktop',
      },
      {
        id: 'edits',
        title: 'Az önce değiştirdiğin satırın üstüne yazamaz.',
        body: 'Bu, satır düzenlemeleri için de geçerli. fcode yazmadan önce satır numarasını ve hash değerini denetler; /undo son değişikliği geri alır.',
        linkLabel: 'CLI & TUI',
        linkPath: 'cli-tui',
      },
      {
        id: 'sandbox',
        title: 'Komutlar sandbox içinde çalışır.',
        body: "Bu, yerel oturumlar için geçerli: Linux'ta Landlock, macOS'ta Seatbelt, Windows'ta AppContainer. Sandbox başlatılamazsa komut çalışmaz; uzak WSL ve SSH oturumlarında henüz sandbox yok.",
        linkLabel: 'Güvenlik modeli',
        linkPath: 'security',
      },
      {
        id: 'models',
        title: 'İstediğin modeli kullan.',
        body: "Ollama, LM Studio, llama.cpp ya da vLLM'i yerel olarak çalıştır; Anthropic, OpenAI veya Gemini'ye kendi anahtarınla bağlan.",
        linkLabel: 'Sağlayıcılar',
        linkPath: 'providers',
      },
    ],
    session: {
      terminalTitle: 'terminal',
      terminalAlt: 'fcode v1.0.7-rc.2 tarihsel terminal kaydı; karşılama ekranını ve oturum istemini gösteriyor.',
      desktopTitle: 'masaüstü',
      desktopDarkAlt: 'fcode masaüstü uygulaması koyu temada acme-api içinde Retry-After başlığı ekleyen, dosya düzenleme farkı ve geçen testleri gösteren bir oturum gösteriyor.',
      desktopLightAlt: 'fcode masaüstü uygulaması açık temada acme-api içinde Retry-After başlığı ekleyen, dosya düzenleme farkı ve geçen testleri gösteren bir oturum gösteriyor.',
    },
    edit: {
      windowTitle: 'düzenleme denetimi',
      ariaLabel: 'Terminal örneği: eski satır çapası reddedilir, sonra /undo dosyayı geri alır.',
      sawLabel: 'ajan gördü',
      sawLine: '12#173e4451| let retries = 3;',
      fileLabel: 'dosyada',
      fileLine: '12#a81c1972| let retries = 5;',
      resultLabel: 'sonuç',
      result: 'stale anchor',
      undoLabel: 'geri al',
      undoLine: '/undo',
    },
    sandbox: {
      windowTitle: 'sandbox',
      ariaLabel: 'Yerel oturumlarda sandbox erişimi.',
      rows: [
        { id: 'project', label: 'projen', state: 'izinli', tone: 'allow' },
        { id: 'ssh', label: '~/.ssh', state: 'engelli', tone: 'block' },
        { id: 'tools', label: 'sistem araçları', state: 'izinli', tone: 'allow' },
      ],
    },
    models: {
      windowTitle: 'sağlayıcılar',
      ariaLabel: 'Desteklenen model sağlayıcıları.',
      names: ['Ollama', 'LM Studio', 'llama.cpp', 'vLLM', 'Anthropic', 'OpenAI', 'Gemini'],
    },
    speed: {
      title: 'Küçük ve hızlı.',
      metrics: [
        { value: '1.27 ms', caption: "Ubuntu'da fcode --version" },
        { value: '15.1 MiB', caption: 'boşta bekleyen daemon belleği' },
      ],
      benchmarks: 'Kıyaslamalar sayfası',
      source: 'Kaynak: results.json',
    },
    addons: {
      label: 'Ek paketler',
      items: [
        {
          name: 'fsecurity',
          description: 'Kapsamı sınırlı güvenlik denetimleri ve SARIF raporları.',
          href: 'https://github.com/ftooling/fsecurity',
        },
        {
          name: 'fmath',
          description: 'Kesin matematik ve Lean 4 kanıt kontrolleri.',
          href: 'https://github.com/ftooling/fmath',
        },
        {
          name: 'freverse',
          description: 'ELF, PE ve Mach-O ikilileri için statik analiz.',
          href: 'https://github.com/ftooling/freverse',
        },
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
      tryLabel: 'Dene',
      rowsLabel: { unix: 'macOS / Linux', windows: 'Windows', npm: 'npm', brew: 'brew', scoop: 'scoop' },
    },
  },
}
