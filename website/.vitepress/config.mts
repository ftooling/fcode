// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { defineConfig, type HeadConfig } from 'vitepress'
import { LOCALE_MEMORY_SCRIPT } from './theme/locales/index.ts'
import { generateMarkdownAndLlms } from './llms.ts'
import {
  discoverPages,
  pageMarkdownUrl,
  pageRoute,
  PREVIEW_HEIGHT,
  PREVIEW_WIDTH,
  previewOutputPath,
  SITE,
  SITE_BASE,
  type SiteLocale,
} from './pages.ts'
import { generatePreviews } from './previews.ts'

const websiteRoot = fileURLToPath(new URL('..', import.meta.url))
const releaseData = JSON.parse(
  readFileSync(new URL('../public/releases.json', import.meta.url), 'utf8'),
) as { releases?: Array<{ version?: string }> }
const softwareVersion = releaseData.releases?.[0]?.version
if (!softwareVersion) throw new Error('website: releases.json is missing the latest release version')

const descriptionEn =
  'fcode is an open source, local-first coding agent written in Rust: terminal UI, desktop app, CLI and MCP share one daemon on your own machine.'
const descriptionTr =
  "fcode, Rust ile yazılmış açık kaynak, yerel öncelikli bir kodlama ajanı: terminal, masaüstü uygulaması, CLI ve MCP tek bir yerel servisi paylaşır."

const github = 'https://github.com/ftooling/fcode'
const site = SITE
const rootSite = 'https://ftooling.dev'

const LOCALE_META: Record<
  SiteLocale,
  { lang: string; ogLocale: string; description: string; softwareDescription: string; homeTitle: string }
> = {
  en: {
    lang: 'en-US',
    ogLocale: 'en_US',
    description: descriptionEn,
    softwareDescription:
      'Open source, local-first coding agent written in Rust: terminal UI, desktop app, CLI and MCP share one daemon on your own machine.',
    homeTitle: 'fcode · native Rust coding agent',
  },
  tr: {
    lang: 'tr-TR',
    ogLocale: 'tr_TR',
    description: descriptionTr,
    softwareDescription:
      'Rust ile yazılmış açık kaynak, yerel öncelikli kodlama ajanı: terminal, masaüstü uygulaması, CLI ve MCP tek bir yerel daemon üzerinde çalışır.',
    homeTitle: 'fcode · yerel Rust kodlama ajanı',
  },
}

interface BreadcrumbContext {
  isHome: boolean
  canonical: string
  label: string
}

function structuredData(locale: SiteLocale, breadcrumb: BreadcrumbContext) {
  const meta = LOCALE_META[locale]
  const homeUrl = locale === 'tr' ? `${site}/tr/` : `${site}/`
  const homeLabel = locale === 'tr' ? 'Ana Sayfa' : 'Home'
  const breadcrumbItems = [
    {
      '@type': 'ListItem',
      position: 1,
      name: homeLabel,
      item: homeUrl,
    },
  ]
  if (!breadcrumb.isHome) {
    breadcrumbItems.push({
      '@type': 'ListItem',
      position: 2,
      name: breadcrumb.label,
      item: breadcrumb.canonical,
    })
  }
  return {
    '@context': 'https://schema.org',
    '@graph': [
      {
        '@type': 'SoftwareApplication',
        name: 'fcode',
        applicationCategory: 'DeveloperApplication',
        operatingSystem: 'Windows, Linux, macOS',
        description: meta.softwareDescription,
        url: `${site}/`,
        downloadUrl: `${site}/getting-started`,
        softwareVersion,
        license: 'https://www.gnu.org/licenses/agpl-3.0.html',
        isAccessibleForFree: true,
        availableLanguage: ['English', 'Turkish'],
        codeRepository: github,
        offers: {
          '@type': 'Offer',
          price: '0',
          priceCurrency: 'USD',
        },
        publisher: {
          '@type': 'Organization',
          name: 'ftooling',
          url: rootSite,
        },
      },
      {
        '@type': 'Organization',
        name: 'ftooling',
        url: rootSite,
        email: 'hello@ftooling.dev',
        logo: `${site}/fcode-mark.svg`,
        sameAs: ['https://github.com/ftooling', github],
      },
      {
        '@type': 'BreadcrumbList',
        itemListElement: breadcrumbItems,
      },
    ],
  }
}

function themeConfigFor(locale: SiteLocale) {
  const isTr = locale === 'tr'
  const prefix = isTr ? '/tr' : ''
  const docsLinks = (path: string) => `${prefix}/${path}`
  return {
    logo: { light: '/fcode-mark-light.svg', dark: '/fcode-mark-on-dark.svg' },
    // The custom theme renders the stacked fcode / f*ckcode wordmark in the
    // top-left lockup; the title anchor links to the locale home.
    siteTitle: false,
    siteTitleString: LOCALE_META[locale].homeTitle,
    nav: isTr
      ? [
          { text: 'Rehber', link: docsLinks('getting-started') },
          { text: 'CLI & TUI', link: docsLinks('cli-tui') },
          { text: 'Masaüstü', link: docsLinks('desktop') },
          { text: 'Swarm', link: docsLinks('swarm') },
          { text: 'ftooling.dev', link: `${rootSite}/tr/`, target: '_self' },
          { text: 'Blog', link: `${rootSite}/tr/blog/`, target: '_self' },
          {
            text: `v${softwareVersion}`,
            link: 'https://github.com/ftooling/fcode/releases',
            target: '_blank',
            rel: 'noopener noreferrer',
          },
        ]
      : [
          { text: 'Guide', link: docsLinks('getting-started') },
          { text: 'CLI & TUI', link: docsLinks('cli-tui') },
          { text: 'Desktop', link: docsLinks('desktop') },
          { text: 'Swarm', link: docsLinks('swarm') },
          { text: 'ftooling.dev', link: `${rootSite}/`, target: '_self' },
          { text: 'Blog', link: `${rootSite}/blog/`, target: '_self' },
          {
            text: `v${softwareVersion}`,
            link: 'https://github.com/ftooling/fcode/releases',
            target: '_blank',
            rel: 'noopener noreferrer',
          },
        ],
    sidebar: {
      [isTr ? '/tr/' : '/']: isTr
        ? [
            {
              text: 'Giriş',
              collapsed: false,
              items: [
                { text: 'Genel Bakış', link: '/tr/' },
                { text: 'Başlangıç', link: '/tr/getting-started' },
                { text: 'Harness Köprüleri', link: '/tr/harness-bridges' },
              ],
            },
            {
              text: 'İstemciler',
              collapsed: false,
              items: [
                { text: 'CLI & TUI', link: '/tr/cli-tui' },
                { text: 'Masaüstü Uygulaması', link: '/tr/desktop' },
              ],
            },
            {
              text: 'Çalışma Zamanı',
              collapsed: false,
              items: [
                { text: 'Swarm Orkestrasyonu', link: '/tr/swarm' },
                { text: 'Sağlayıcılar ve Modeller', link: '/tr/providers' },
                { text: 'Uzantılar: MCP, Dikey Paketler, Beceriler', link: '/tr/extensions' },
                { text: 'Bellek', link: '/tr/memory' },
                { text: 'Güvenlik Modeli', link: '/tr/security' },
                { text: 'Gizlilik Politikası', link: '/tr/privacy' },
              ],
            },
            {
              text: 'Başvuru',
              collapsed: false,
              items: [
                { text: 'Kıyaslamalar', link: '/tr/benchmarks' },
                { text: 'Karşılaştırma', link: '/tr/compare' },
                { text: 'Sürüm Notları', link: '/tr/changelog' },
                { text: 'Açık Standartlar', link: '/tr/standards' },
                { text: 'Katkıda Bulunma', link: '/tr/contributing' },
              ],
            },
          ]
        : [
            {
              text: 'Introduction',
              collapsed: false,
              items: [
                { text: 'Overview', link: '/' },
                { text: 'Getting Started', link: '/getting-started' },
                { text: 'Harness Bridges', link: '/harness-bridges' },
              ],
            },
            {
              text: 'Clients',
              collapsed: false,
              items: [
                { text: 'CLI & TUI', link: '/cli-tui' },
                { text: 'Desktop App', link: '/desktop' },
              ],
            },
            {
              text: 'Runtime',
              collapsed: false,
              items: [
                { text: 'Swarm Orchestration', link: '/swarm' },
                { text: 'Providers & Models', link: '/providers' },
                { text: 'Extensions: MCP, Plugins, Skills', link: '/extensions' },
                { text: 'Memory', link: '/memory' },
                { text: 'Security Model', link: '/security' },
                { text: 'Privacy Policy', link: '/privacy' },
              ],
            },
            {
              text: 'Reference',
              collapsed: false,
              items: [
                { text: 'Benchmarks', link: '/benchmarks' },
                { text: 'Compare', link: '/compare' },
                { text: 'Changelog', link: '/changelog' },
                { text: 'Open Standards', link: '/standards' },
                { text: 'Contributing', link: '/contributing' },
              ],
            },
          ],
    },
    search: {
      provider: 'local',
      options: {
        detailedView: true,
      },
    },
    socialLinks: [{ icon: 'github', link: github }],
    outline: {
      level: [2, 3],
      label: isTr ? 'Bu sayfada' : 'On this page',
    },
    lastUpdatedText: isTr ? 'Güncellendi' : 'Updated',
    docFooter: {
      prev: isTr ? 'Önceki' : 'Previous',
      next: isTr ? 'Sonraki' : 'Next',
    },
    darkModeSwitchLabel: isTr ? 'Tema' : 'Theme',
    lightModeSwitchTitle: isTr ? 'Açık temaya geç' : 'Switch to light theme',
    darkModeSwitchTitle: isTr ? 'Koyu temaya geç' : 'Switch to dark theme',
    sidebarMenuLabel: isTr ? 'Menü' : 'Menu',
    returnToTopLabel: isTr ? 'Başa dön' : 'Return to top',
    langMenuLabel: isTr ? 'Dili değiştir' : 'Change language',
    externalLinkIcon: false,
  }
}

function buildPageHead(relativePath: string, title: string | undefined, description: string | undefined): HeadConfig[] {
  const isTr = relativePath.startsWith('tr/')
  const locale: SiteLocale = isTr ? 'tr' : 'en'
  const meta = LOCALE_META[locale]
  const route = pageRoute(relativePath)
  const enUrl = route ? `${site}/${route}` : `${site}/`
  const trUrl = route ? `${site}/tr/${route}` : `${site}/tr/`
  const canonical = isTr ? trUrl : enUrl
  const isHome = route === ''
  const pageTitle = isHome
    ? meta.homeTitle
    : title
      ? `${title} · fcode`
      : meta.homeTitle
  if (!description) {
    throw new Error(`site pages: ${relativePath} is missing a description`)
  }
  const pageDescription = description
  const pageOgImage = `${site}/${previewOutputPath(relativePath)}`
  const previewLabel = title || meta.homeTitle
  const previewAlt = isTr
    ? `${previewLabel} dokümantasyon önizlemesi`
    : `${previewLabel} documentation preview`
  const markdownHref = pageMarkdownUrl(relativePath)
  const head: HeadConfig[] = [
    ['meta', { name: 'robots', content: 'index, follow, max-image-preview:large' }],
    ['link', { rel: 'canonical', href: canonical }],
    ['link', { rel: 'alternate', hreflang: 'en', href: enUrl }],
    ['link', { rel: 'alternate', hreflang: 'tr', href: trUrl }],
    ['link', { rel: 'alternate', hreflang: 'x-default', href: enUrl }],
    ['link', { rel: 'alternate', type: 'text/markdown', href: markdownHref }],
    ['link', { rel: 'describedby', href: `${site}/llms.txt` }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:site_name', content: 'fcode' }],
    ['meta', { property: 'og:title', content: pageTitle }],
    ['meta', { property: 'og:description', content: pageDescription }],
    ['meta', { property: 'og:url', content: canonical }],
    ['meta', { property: 'og:locale', content: meta.ogLocale }],
    ['meta', { property: 'og:locale:alternate', content: isTr ? 'en_US' : 'tr_TR' }],
    ['meta', { property: 'og:image', content: pageOgImage }],
    ['meta', { property: 'og:image:secure_url', content: pageOgImage }],
    ['meta', { property: 'og:image:type', content: 'image/png' }],
    ['meta', { property: 'og:image:width', content: String(PREVIEW_WIDTH) }],
    ['meta', { property: 'og:image:height', content: String(PREVIEW_HEIGHT) }],
    ['meta', { property: 'og:image:alt', content: previewAlt }],
    ['meta', { name: 'twitter:card', content: 'summary_large_image' }],
    ['meta', { name: 'twitter:title', content: pageTitle }],
    ['meta', { name: 'twitter:description', content: pageDescription }],
    ['meta', { name: 'twitter:image', content: pageOgImage }],
    ['meta', { name: 'twitter:image:alt', content: previewAlt }],
    [
      'script',
      { type: 'application/ld+json' },
      JSON.stringify(
        structuredData(locale, { isHome, canonical, label: title || meta.homeTitle }),
      ).replace(/</g, '\\u003c'),
    ],
  ]
  if (isTr) {
    head.push([
      'link',
      {
        rel: 'preload',
        href: '/fcode/fonts/archivo-latin-ext-wght-normal.woff2',
        as: 'font',
        type: 'font/woff2',
        crossorigin: '',
      },
    ])
  }
  return head
}

export default defineConfig({
  title: 'fcode',
  description: descriptionEn,
  base: '/fcode/',
  cleanUrls: true,
  appearance: 'dark',
  lastUpdated: false,
  ignoreDeadLinks: false,
  srcExclude: ['README.md', 'test-results/**', 'playwright-report/**', 'node_modules/**'],
  locales: {
    root: {
      label: 'English',
      lang: LOCALE_META.en.lang,
      title: 'fcode',
      description: descriptionEn,
      themeConfig: themeConfigFor('en'),
    },
    tr: {
      label: 'Türkçe',
      lang: LOCALE_META.tr.lang,
      title: 'fcode',
      description: descriptionTr,
      themeConfig: themeConfigFor('tr'),
    },
  },
  sitemap: {
    hostname: `${site}/`,
    transformItems(items) {
      return items.map((item) => {
        const rawUrl = String(item.url ?? '')
        let pathname = rawUrl
        try {
          pathname = new URL(rawUrl, `${site}/`).pathname
        } catch {
          pathname = rawUrl
        }
        const relative = pathname.replace(/^\/fcode\/?/, '').replace(/\/$/, '')
        const route = relative.startsWith('tr/')
          ? relative.slice(3)
          : relative === 'tr'
            ? ''
            : relative
        const enUrl = route ? `${site}/${route}` : `${site}/`
        const trUrl = route ? `${site}/tr/${route}` : `${site}/tr/`
        return {
          ...item,
          links: [
            { lang: 'en', url: enUrl },
            { lang: 'tr', url: trUrl },
            { lang: 'x-default', url: enUrl },
          ],
        }
      })
    },
  },
  head: [
    ['link', { rel: 'icon', href: '/fcode/favicon.ico' }],
    ['link', { rel: 'icon', type: 'image/svg+xml', href: '/fcode/fcode-mark.svg' }],
    [
      'link',
      {
        rel: 'preload',
        href: '/fcode/fonts/archivo-latin-wght-normal.woff2',
        as: 'font',
        type: 'font/woff2',
        crossorigin: '',
      },
    ],
    [
      'link',
      {
        rel: 'preload',
        href: '/fcode/fonts/ibm-plex-mono-latin-400-normal.woff2',
        as: 'font',
        type: 'font/woff2',
        crossorigin: '',
      },
    ],
    ['meta', { name: 'theme-color', content: '#090d12' }],
    ['meta', { name: 'application-name', content: 'fcode' }],
    ['meta', { name: 'author', content: 'ftooling' }],
    ['script', {}, LOCALE_MEMORY_SCRIPT],
    // Documentation-site analytics only. Local fcode binaries never load this
    // script. It also never runs on localhost/127.0.0.1, and the loader honors
    // Do Not Track / Global Privacy Control by skipping the request entirely
    // when either signal is enabled.
    [
      'script',
      {},
      `(function (e) {
  var host = e.location && e.location.hostname;
  if (host === 'localhost' || host === '127.0.0.1') return;
  if (e.navigator && e.navigator.doNotTrack !== '1' && !e.navigator.globalPrivacyControl) {
    (function (c, l, a, r, i, t, y) {
      c[a] = c[a] || function () { (c[a].q = c[a].q || []).push(arguments); };
      t = l.createElement(r); t.async = 1; t.src = 'https://www.clarity.ms/tag/' + i;
      y = l.getElementsByTagName(r)[0]; y.parentNode.insertBefore(t, y);
    })(e, document, 'clarity', 'script', 'zyxkvr3xge');
  }
})(window);`,
    ],
  ],
  markdown: {
    lineNumbers: true,
  },
  // VitePress reads the local-search provider from the top-level themeConfig at
  // build time; locale themeConfig layers override navigation and labels.
  themeConfig: {
    search: {
      provider: 'local',
      options: {
        detailedView: true,
      },
    },
  },
  transformHead({ pageData }) {
    if (pageData.relativePath === '404.md') {
      return [['meta', { name: 'robots', content: 'noindex, follow' }]]
    }
    return buildPageHead(pageData.relativePath, pageData.title, pageData.description)
  },
  async buildEnd(siteConfig) {
    const srcDir = siteConfig.srcDir || websiteRoot
    const outDir = siteConfig.outDir || `${websiteRoot}/.vitepress/dist`
    const pages = discoverPages(srcDir)
    await generateMarkdownAndLlms({ pages, outDir, version: softwareVersion, base: SITE_BASE })
    await generatePreviews({
      pages,
      outDir,
      publicDir: `${websiteRoot}/public`,
      version: softwareVersion,
    })
  },
})
