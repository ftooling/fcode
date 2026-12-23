// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { defineConfig } from 'vitepress'

const description =
  'fcode is a native Rust coding-agent harness: one event-sourced daemon, a Ratatui TUI, a Tauri v2 desktop app, a native swarm, and a strict multi-provider model allowlist.'

const github = 'https://github.com/ftooling/fcode'
const site = 'https://ftooling.dev/fcode'
const rootSite = 'https://ftooling.dev'

const structuredData = {
  '@context': 'https://schema.org',
  '@graph': [
    {
      '@type': 'SoftwareApplication',
      name: 'fcode',
      applicationCategory: 'DeveloperApplication',
      operatingSystem: 'Windows, Linux, macOS',
      description,
      url: `${site}/`,
      downloadUrl: `${site}/getting-started`,
      softwareVersion: '1.0.6',
      license: 'https://www.gnu.org/licenses/agpl-3.0.html',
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
  ],
}

export default defineConfig({
  title: 'fcode',
  description,
  base: '/fcode/',
  cleanUrls: true,
  appearance: 'dark',
  lastUpdated: false,
  ignoreDeadLinks: false,
  sitemap: {
    hostname: `${site}/`,
  },
  head: [
    ['link', { rel: 'icon', href: '/fcode/favicon.ico' }],
    ['link', { rel: 'icon', type: 'image/svg+xml', href: '/fcode/fcode-mark.svg' }],
    ['link', { rel: 'canonical', href: `${site}/` }],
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
    ['meta', { name: 'robots', content: 'index, follow' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:site_name', content: 'fcode' }],
    ['meta', { property: 'og:title', content: 'fcode · native coding-agent harness' }],
    ['meta', { property: 'og:description', content: description }],
    ['meta', { property: 'og:url', content: `${site}/` }],
    ['meta', { property: 'og:image', content: `${site}/og-image.png` }],
    ['meta', { property: 'og:image:type', content: 'image/png' }],
    ['meta', { property: 'og:image:width', content: '1200' }],
    ['meta', { property: 'og:image:height', content: '630' }],
    ['meta', { property: 'og:image:alt', content: 'fcode · native coding-agent harness' }],
    ['meta', { name: 'twitter:card', content: 'summary_large_image' }],
    ['meta', { name: 'twitter:title', content: 'fcode · native coding-agent harness' }],
    ['meta', { name: 'twitter:description', content: description }],
    ['meta', { name: 'twitter:image', content: `${site}/og-image.png` }],
    ['meta', { name: 'twitter:image:alt', content: 'fcode · native coding-agent harness' }],
    ['script', { type: 'application/ld+json' }, JSON.stringify(structuredData)],
  ],
  markdown: {
    lineNumbers: true,
  },
  themeConfig: {
    logo: '/fcode-mark-on-dark.svg',
    // The custom theme renders the stacked fcode / f*ckcode wordmark in the
    // top-left lockup; the title anchor links to /fcode/.
    siteTitle: false,
    siteTitleString: 'fcode · native coding-agent harness',
    nav: [
      { text: 'ftooling.dev', link: rootSite },
      { text: 'Guide', link: '/getting-started' },
      { text: 'CLI & TUI', link: '/cli-tui' },
      { text: 'Desktop', link: '/desktop' },
      { text: 'Swarm', link: '/swarm' },
      {
        text: 'Reference',
        items: [
          { text: 'Providers & Models', link: '/providers' },
          { text: 'Extensions', link: '/extensions' },
          { text: 'Memory', link: '/memory' },
          { text: 'Security', link: '/security' },
          { text: 'Privacy', link: '/privacy' },
          { text: 'Benchmarks', link: '/benchmarks' },
          { text: 'Open Standards', link: '/standards' },
        ],
      },
      { text: 'v1.0.6', link: 'https://github.com/ftooling/fcode/releases' },
    ],
    sidebar: {
      '/': [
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
      label: 'On this page',
    },
    lastUpdatedText: 'Updated',
    docFooter: {
      prev: 'Previous',
      next: 'Next',
    },
    darkModeSwitchLabel: 'Theme',
    lightModeSwitchTitle: 'Switch to light theme',
    darkModeSwitchTitle: 'Switch to dark theme',
    sidebarMenuLabel: 'Menu',
    returnToTopLabel: 'Return to top',
    langMenuLabel: 'Change language',
    externalLinkIcon: true,
    footer: {
      message: 'Native coding-agent harness · AGPL-3.0-or-later',
      copyright: 'Copyright (C) 2026 Furkan Köykıran',
    },
  },
})
