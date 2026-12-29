// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join, relative, sep } from 'node:path'
import matter from 'gray-matter'

export type SiteLocale = 'en' | 'tr'

export interface PageMeta {
  relativePath: string
  sourcePath: string
  locale: SiteLocale
  route: string
  title: string
  previewTitle: string
  tagline: string
  description: string
  frontmatter: Record<string, unknown>
  body: string
  source: string
}

export const SITE = 'https://ftooling.dev/fcode'
export const SITE_BASE = '/fcode/'
export const PREVIEW_WIDTH = 1200
export const PREVIEW_HEIGHT = 630

export const PAGE_ORDER = [
  '',
  'getting-started',
  'harness-bridges',
  'cli-tui',
  'desktop',
  'swarm',
  'providers',
  'extensions',
  'memory',
  'security',
  'privacy',
  'benchmarks',
  'standards',
  'contributing',
]

const IGNORED_DIRS = new Set([
  '.git',
  '.vitepress',
  'dist',
  'e2e',
  'node_modules',
  'playwright-report',
  'public',
  'test-results',
])

function toPosix(path: string): string {
  return path.split(sep).join('/')
}

function frontmatterText(data: Record<string, unknown>, key: string): string {
  const value = data[key]
  return typeof value === 'string' ? value.trim() : ''
}

export function cleanTitle(title: string): string {
  return title.replace(/\s*\(v?\d+(?:\.\d+)+\)\s*$/, '').trim() || title
}

function markdownFiles(srcDir: string): string[] {
  const files: string[] = []
  const walk = (dir: string) => {
    if (!existsSync(dir)) return
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.isDirectory()) {
        if (IGNORED_DIRS.has(entry.name)) continue
        walk(join(dir, entry.name))
        continue
      }
      if (!entry.isFile() || !entry.name.endsWith('.md')) continue
      if (entry.name === 'README.md' || entry.name === '404.md') continue
      files.push(join(dir, entry.name))
    }
  }
  walk(srcDir)
  return files.sort()
}

export function pageLocale(relativePath: string): SiteLocale {
  return relativePath.startsWith('tr/') ? 'tr' : 'en'
}

export function pageRoute(relativePath: string): string {
  const stripped = relativePath.replace(/^tr\//, '').replace(/\.md$/, '')
  return stripped === 'index' || stripped === '' ? '' : stripped
}

export function previewOutputPath(relativePath: string): string {
  const locale = pageLocale(relativePath)
  const slug = relativePath.replace(/^tr\//, '').replace(/\.md$/, '') || 'index'
  return `og/${locale}/${slug === 'index' ? 'index' : slug}.png`
}

export function markdownOutputPath(relativePath: string): string {
  return relativePath
}

export function pageMarkdownUrl(relativePath: string): string {
  return `${SITE_BASE}${relativePath}`
}

export function pageHtmlUrl(relativePath: string): string {
  const locale = pageLocale(relativePath)
  const route = pageRoute(relativePath)
  if (locale === 'tr') return route ? `${SITE}/tr/${route}` : `${SITE}/tr/`
  return route ? `${SITE}/${route}` : `${SITE}/`
}

export function discoverPages(srcDir: string): PageMeta[] {
  return markdownFiles(srcDir).map((sourcePath) => {
    const relativePath = toPosix(relative(srcDir, sourcePath))
    const source = readFileSync(sourcePath, 'utf8')
    const { data, content } = matter(source)
    const frontmatter = data as Record<string, unknown>
    const heading = /^#\s+(.+?)\s*$/m.exec(content)
    const title = frontmatterText(frontmatter, 'title') || heading?.[1]?.trim() || ''
    return {
      relativePath,
      sourcePath,
      locale: pageLocale(relativePath),
      route: pageRoute(relativePath),
      title,
      previewTitle: frontmatterText(frontmatter, 'previewTitle') || cleanTitle(title),
      tagline: frontmatterText(frontmatter, 'tagline'),
      description: frontmatterText(frontmatter, 'description'),
      frontmatter,
      body: content,
      source,
    }
  })
}

export function orderedPages(pages: PageMeta[]): PageMeta[] {
  const order = new Map(PAGE_ORDER.map((route, index) => [route, index]))
  const rank = (page: PageMeta) => order.get(page.route) ?? PAGE_ORDER.length
  return [...pages].sort((first, second) => {
    if (first.locale !== second.locale) return first.locale === 'en' ? -1 : 1
    const delta = rank(first) - rank(second)
    if (delta !== 0) return delta
    return first.route.localeCompare(second.route)
  })
}
