// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { mkdir, writeFile } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import {
  markdownOutputPath,
  orderedPages,
  pageHtmlUrl,
  SITE,
  SITE_BASE,
  type PageMeta,
  type SiteLocale,
} from './pages.ts'

interface GeneratorOptions {
  pages: PageMeta[]
  outDir: string
  version: string
  base?: string
}

function localizeLinks(markdown: string, base: string): string {
  const escapedBase = base.endsWith('/') ? base : `${base}/`
  return markdown.replace(/\]\(\/(?!\/|fcode\/)/g, `](${escapedBase}`)
}

function displayTitle(page: PageMeta): string {
  if (page.route === '') return page.locale === 'tr' ? 'Genel Bakış' : 'Overview'
  return page.title.replace(/\s*\(v?\d+(?:\.\d+)+\)\s*$/, '').trim() || page.title
}

function entriesFor(pages: PageMeta[]): string {
  return pages
    .map((page) => `- [${displayTitle(page)}](${pageHtmlUrl(page.relativePath)}): ${page.description}`)
    .join('\n')
}

function localeSection(locale: SiteLocale, pages: PageMeta[]): string {
  const heading = locale === 'tr' ? 'Türkçe' : 'English'
  return `## ${heading}\n\n${entriesFor(pages)}`
}

function indexPage(pages: PageMeta[], locale: SiteLocale): PageMeta {
  const found = pages.find((page) => page.locale === locale && page.route === '')
  if (!found) throw new Error(`llms: missing ${locale} home page`)
  return found
}

function buildLlmsTxt(pages: PageMeta[], version: string): string {
  const english = pages.filter((page) => page.locale === 'en')
  const turkish = pages.filter((page) => page.locale === 'tr')
  const summary = indexPage(pages, 'en').description
  return [
    '# fcode',
    '',
    `> ${summary} Release v${version}. License: AGPL-3.0-or-later. Publisher: ftooling.`,
    '',
    `Base URL: ${SITE}/`,
    `Full reference: ${SITE}/llms-full.txt`,
    '',
    localeSection('en', english),
    '',
    localeSection('tr', turkish),
    '',
  ].join('\n')
}

function buildLlmsFullTxt(pages: PageMeta[], version: string, base: string): string {
  const summary = indexPage(pages, 'en').description
  const parts: string[] = [
    '# fcode full documentation',
    '',
    `> ${summary}`,
    `> Release v${version}. License: AGPL-3.0-or-later. Publisher: ftooling.`,
    `> Source: https://github.com/ftooling/fcode`,
  ]
  for (const locale of ['en', 'tr'] as const) {
    parts.push('', locale === 'tr' ? '# Türkçe' : '# English')
    for (const page of pages.filter((candidate) => candidate.locale === locale)) {
      parts.push(
        '',
        '---',
        '',
        `<!-- page: ${SITE}/${page.relativePath} -->`,
        '',
        localizeLinks(page.body.trim(), base),
      )
    }
  }
  parts.push('')
  return parts.join('\n')
}

export async function generateMarkdownAndLlms({
  pages,
  outDir,
  version,
  base = SITE_BASE,
}: GeneratorOptions): Promise<void> {
  const ordered = orderedPages(pages)
  for (const page of pages) {
    const target = resolve(outDir, markdownOutputPath(page.relativePath))
    await mkdir(dirname(target), { recursive: true })
    await writeFile(target, localizeLinks(page.source, base), 'utf8')
  }
  await writeFile(resolve(outDir, 'llms.txt'), buildLlmsTxt(ordered, version), 'utf8')
  await writeFile(resolve(outDir, 'llms-full.txt'), buildLlmsFullTxt(ordered, version, base), 'utf8')
}
