// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { mkdir, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import satori from 'satori'
import sharp from 'sharp'
import subsetFont from 'subset-font'
import {
  PREVIEW_HEIGHT,
  PREVIEW_MAX_BYTES,
  PREVIEW_WIDTH,
  previewOutputPath,
  type PageMeta,
} from './pages.ts'

const BG = '#090d12'
const TEXT_1 = '#f4f5f7'
const TEXT_2 = '#a3b0be'
const BORDER = '#1e2935'
const ACCENT = '#e5484d'
const SAFE_MARGIN = 64

interface PreviewOptions {
  pages: PageMeta[]
  outDir: string
  publicDir: string
  version: string
}

type SatoriNode = {
  type: string
  props: Record<string, unknown>
}

function text(value: string): SatoriNode {
  return { type: 'div', props: { children: value } }
}

function buildCharset(pages: PageMeta[], version: string): string {
  const labels = ['DOCUMENTATION / ENGLISH', 'DOKÜMANTASYON / TÜRKÇE', 'fcode', 'ftooling.dev/fcode', `v${version}`]
  const characters = new Set([
    ...'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789 .,:;/()+-_\'&',
    ...'ÇĞİÖŞÜçğıöşü',
    ...labels.join(''),
    ...pages.map((page) => page.title).join(''),
  ])
  return [...characters].join('')
}

async function loadFonts(publicDir: string, charset: string) {
  const fontsDir = join(publicDir, 'fonts')
  const archivoLatin = readFileSync(join(fontsDir, 'archivo-latin-wght-normal.woff2'))
  const archivoExt = readFileSync(join(fontsDir, 'archivo-latin-ext-wght-normal.woff2'))
  const monoLatin = readFileSync(join(fontsDir, 'ibm-plex-mono-latin-500-normal.woff2'))
  const monoExt = readFileSync(join(fontsDir, 'ibm-plex-mono-latin-ext-500-normal.woff2'))
  const [latinBold, extBold, monoLatinSubset, monoExtSubset] = await Promise.all([
    subsetFont(archivoLatin, charset, { targetFormat: 'sfnt', variationAxes: { wght: 800 } }),
    subsetFont(archivoExt, charset, { targetFormat: 'sfnt', variationAxes: { wght: 800 } }),
    subsetFont(monoLatin, charset, { targetFormat: 'sfnt' }),
    subsetFont(monoExt, charset, { targetFormat: 'sfnt' }),
  ])
  return [
    { name: 'Archivo', data: latinBold, weight: 800 as const, style: 'normal' as const },
    { name: 'Archivo Ext', data: extBold, weight: 800 as const, style: 'normal' as const },
    { name: 'IBM Plex Mono', data: monoLatinSubset, weight: 500 as const, style: 'normal' as const },
    { name: 'IBM Plex Mono Ext', data: monoExtSubset, weight: 500 as const, style: 'normal' as const },
  ]
}

function titleSize(title: string): number {
  const length = [...title].length
  if (length > 34) return 58
  if (length > 26) return 64
  return 72
}

function previewTree(page: PageMeta, version: string, markData: string): SatoriNode {
  const isTr = page.locale === 'tr'
  const label = isTr ? 'DOKÜMANTASYON / TÜRKÇE' : 'DOCUMENTATION / ENGLISH'
  return {
    type: 'div',
    props: {
      style: {
        width: PREVIEW_WIDTH,
        height: PREVIEW_HEIGHT,
        display: 'flex',
        flexDirection: 'column',
        justifyContent: 'space-between',
        padding: 84,
        background: BG,
        color: TEXT_1,
        fontFamily: ['Archivo', 'Archivo Ext'],
        boxSizing: 'border-box',
      },
      children: [
        {
          type: 'div',
          props: {
            style: {
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
            },
            children: [
              {
                type: 'div',
                props: {
                  style: { display: 'flex', alignItems: 'center', gap: 18 },
                  children: [
                    { type: 'img', props: { src: markData, width: 54, height: 54 } },
                    {
                      type: 'div',
                      props: {
                        style: { fontSize: 34, fontWeight: 800, lineHeight: 1 },
                        children: 'fcode',
                      },
                    },
                  ],
                },
              },
              {
                type: 'div',
                props: {
                  style: {
                    fontFamily: ['IBM Plex Mono', 'IBM Plex Mono Ext'],
                    fontSize: 19,
                    fontWeight: 500,
                    letterSpacing: 1.4,
                    color: TEXT_2,
                  },
                  children: label,
                },
              },
            ],
          },
        },
        {
          type: 'div',
          props: {
            style: { display: 'flex', flexDirection: 'column', gap: 22 },
            children: [
              { type: 'div', props: { style: { width: 72, height: 6, background: ACCENT } } },
              {
                type: 'div',
                props: {
                  style: {
                    fontSize: titleSize(page.title),
                    fontWeight: 800,
                    lineHeight: 1.06,
                    letterSpacing: -0.8,
                    width: PREVIEW_WIDTH - 168,
                  },
                  children: page.title,
                },
              },
            ],
          },
        },
        {
          type: 'div',
          props: {
            style: { display: 'flex', flexDirection: 'column', gap: 18 },
            children: [
              { type: 'div', props: { style: { width: '100%', height: 1, background: BORDER } } },
              {
                type: 'div',
                props: {
                  style: {
                    display: 'flex',
                    justifyContent: 'space-between',
                    fontFamily: ['IBM Plex Mono', 'IBM Plex Mono Ext'],
                    fontSize: 21,
                    fontWeight: 500,
                    color: TEXT_2,
                  },
                  children: [
                    text('ftooling.dev/fcode'),
                    text(`v${version}`),
                  ],
                },
              },
            ],
          },
        },
      ],
    },
  }
}

async function assertPreviewGeometry(png: Buffer, label: string): Promise<void> {
  const metadata = await sharp(png).metadata()
  if (metadata.format !== 'png' || metadata.width !== PREVIEW_WIDTH || metadata.height !== PREVIEW_HEIGHT) {
    throw new Error(
      `previews: ${label} has geometry ${metadata.width}x${metadata.height} ${metadata.format}, expected ${PREVIEW_WIDTH}x${PREVIEW_HEIGHT} png`,
    )
  }
  if (png.byteLength >= PREVIEW_MAX_BYTES) {
    throw new Error(`previews: ${label} is ${png.byteLength} bytes, expected under ${PREVIEW_MAX_BYTES}`)
  }
  const { data, info } = await sharp(png).removeAlpha().raw().toBuffer({ resolveWithObject: true })
  const bg = [9, 13, 18]
  let minX = info.width
  let minY = info.height
  let maxX = -1
  let maxY = -1
  let changed = 0
  for (let y = 0; y < info.height; y += 1) {
    for (let x = 0; x < info.width; x += 1) {
      const offset = (y * info.width + x) * info.channels
      const different =
        Math.abs(data[offset] - bg[0]) > 4 ||
        Math.abs(data[offset + 1] - bg[1]) > 4 ||
        Math.abs(data[offset + 2] - bg[2]) > 4
      if (!different) continue
      changed += 1
      if (x < minX) minX = x
      if (y < minY) minY = y
      if (x > maxX) maxX = x
      if (y > maxY) maxY = y
    }
  }
  if (changed < 1000) throw new Error(`previews: ${label} looks blank`)
  if (
    minX < SAFE_MARGIN ||
    minY < SAFE_MARGIN ||
    maxX >= info.width - SAFE_MARGIN ||
    maxY >= info.height - SAFE_MARGIN
  ) {
    throw new Error(
      `previews: ${label} content outside ${SAFE_MARGIN}px safe margin (${minX},${minY})-(${maxX},${maxY})`,
    )
  }
}

export async function generatePreviews({
  pages,
  outDir,
  publicDir,
  version,
}: PreviewOptions): Promise<void> {
  const charset = buildCharset(pages, version)
  const fonts = await loadFonts(publicDir, charset)
  const markSvg = readFileSync(join(publicDir, 'fcode-mark-on-dark.svg'))
  const markData = `data:image/svg+xml;base64,${markSvg.toString('base64')}`
  const seen = new Set<string>()
  for (const page of pages) {
    const tree = previewTree(page, version, markData)
    const svg = await satori(tree as never, {
      width: PREVIEW_WIDTH,
      height: PREVIEW_HEIGHT,
      fonts,
    })
    const png = await sharp(Buffer.from(svg))
      .flatten({ background: BG })
      .removeAlpha()
      .png({ compressionLevel: 9, adaptiveFiltering: true })
      .toBuffer()
    const label = previewOutputPath(page.relativePath)
    await assertPreviewGeometry(png, label)
    const digest = createHash('sha256').update(png).digest('hex')
    if (seen.has(digest)) throw new Error(`previews: duplicate image generated for ${label}`)
    seen.add(digest)
    const target = resolve(outDir, label)
    await mkdir(dirname(target), { recursive: true })
    await writeFile(target, png)
  }
}
