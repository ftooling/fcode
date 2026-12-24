// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

export type Locale = 'en' | 'tr'

export const LOCALE_STORAGE_KEY = 'ftooling-locale'

export function localeFromRelativePath(relativePath: string | undefined): Locale {
  return relativePath?.startsWith('tr/') ? 'tr' : 'en'
}

export function isLocale(value: string | null | undefined): value is Locale {
  return value === 'en' || value === 'tr'
}

/** Base-relative docs path for a locale, suitable for `withBase`. */
export function docsRoute(locale: Locale, path = ''): string {
  const clean = path.replace(/^\/+/, '').replace(/\.md$/, '')
  if (locale === 'tr') {
    return clean ? `/tr/${clean}` : '/tr/'
  }
  return clean ? `/${clean}` : '/'
}

/** Cross-site portal URL for the active locale. */
export function portalUrl(locale: Locale, path = ''): string {
  const clean = path.replace(/^\/+/, '')
  return locale === 'tr'
    ? `https://ftooling.dev/tr/${clean}`
    : `https://ftooling.dev/${clean}`
}

export function rememberLocale(locale: Locale): void {
  if (typeof window === 'undefined') return
  try {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, locale)
  } catch {
    // The URL stays the source of truth when storage is unavailable.
  }
}

export function localeFromPathname(pathname: string): Locale | null {
  if (pathname === '/fcode/tr' || pathname.startsWith('/fcode/tr/')) return 'tr'
  if (pathname.startsWith('/fcode/')) return 'en'
  if (pathname === '/tr' || pathname.startsWith('/tr/')) return 'tr'
  if (pathname === '/' || pathname.startsWith('/blog/')) return 'en'
  return null
}

export function syncLocaleFromPathname(pathname: string): void {
  const locale = localeFromPathname(pathname)
  if (locale) rememberLocale(locale)
}

export const SHARED_UI: Record<
  Locale,
  {
    skip: string
    menuToggle: string
    themeToLight: string
    themeToDark: string
    languageLabel: string
    switchToEnglish: string
    switchToTurkish: string
    externalNewTab: string
    homeLabel: string
    mobileNavLabel: string
    primaryNavLabel: string
  }
> = {
  en: {
    skip: 'Skip to content',
    menuToggle: 'Toggle navigation menu',
    themeToLight: 'Switch to light theme',
    themeToDark: 'Switch to dark theme',
    languageLabel: 'Language',
    switchToEnglish: 'Switch to English',
    switchToTurkish: 'Switch to Turkish',
    externalNewTab: 'opens in a new tab',
    homeLabel: 'fcode home',
    mobileNavLabel: 'Mobile navigation',
    primaryNavLabel: 'Primary navigation',
  },
  tr: {
    skip: 'İçeriğe geç',
    menuToggle: 'Gezinme menüsünü aç veya kapat',
    themeToLight: 'Açık temaya geç',
    themeToDark: 'Koyu temaya geç',
    languageLabel: 'Dil',
    switchToEnglish: 'İngilizceye geç',
    switchToTurkish: 'Türkçeye geç',
    externalNewTab: 'yeni sekmede açılır',
    homeLabel: 'fcode ana sayfa',
    mobileNavLabel: 'Mobil gezinme',
    primaryNavLabel: 'Birincil gezinme',
  },
}

/** Inlined before hydration so the shared ftooling-locale key tracks the URL. */
export const LOCALE_MEMORY_SCRIPT = `(function(){try{var k='ftooling-locale',p=location.pathname;if(p==='/tr'||p.indexOf('/tr/')===0||p==='/fcode/tr'||p.indexOf('/fcode/tr/')===0){localStorage.setItem(k,'tr');}else if(p==='/'||p.indexOf('/blog/')===0||p.indexOf('/fcode/')===0){localStorage.setItem(k,'en');}}catch(e){}})();`
