// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import brandCopy from "../../../../shared/brand-copy.json";
import en from "./en.json";
import tr from "./tr.json";

export type Locale = "en" | "tr";
export type TranslationKey = keyof typeof en;

const STORAGE_KEY = "fcode-locale";

type BrandCopyLocale = Record<string, string>;
type BrandCopyShape = {
  productName: string;
  locales: Record<string, BrandCopyLocale>;
};

const sharedBrandCopy = brandCopy as BrandCopyShape;

function mergeBrandCopy(base: Dictionary, locale: Locale): Dictionary {
  const shared = sharedBrandCopy.locales[locale] ?? {};
  // Shared brand copy takes precedence so Desktop and TUI never drift.
  return { ...base, ...shared };
}

const dictionaries = {
  en: mergeBrandCopy(en as unknown as Dictionary, "en"),
  tr: mergeBrandCopy(tr as unknown as Dictionary, "tr"),
} as const;

type Dictionary = Record<string, string>;

function isLocale(value: string | null): value is Locale {
  return value === "en" || value === "tr";
}

function readInitialLocale(): Locale {
  if (typeof localStorage === "undefined") return "en";
  const stored = localStorage.getItem(STORAGE_KEY);
  return isLocale(stored) ? stored : "en";
}

let currentLocale: Locale = readInitialLocale();

if (typeof document !== "undefined") {
  document.documentElement.lang = currentLocale;
}

export function getLocale(): Locale {
  return currentLocale;
}

export function setLocale(locale: Locale, persist = true): void {
  currentLocale = locale;

  if (typeof document !== "undefined") {
    document.documentElement.lang = locale;
  }

  if (persist && typeof localStorage !== "undefined") {
    localStorage.setItem(STORAGE_KEY, locale);
  }
}

const warnedMissingKeys = new Set<string>();

export function t(
  key: TranslationKey | string,
  params?: Record<string, string | number>,
): string {
  const active = dictionaries[currentLocale] as unknown as Dictionary;
  const fallback = dictionaries.en as unknown as Dictionary;
  if (!(key in active) && typeof console !== "undefined") {
    const tag = `${currentLocale}:${key}`;
    if (!warnedMissingKeys.has(tag)) {
      warnedMissingKeys.add(tag);
      const isDev = (import.meta as unknown as { env?: { DEV?: boolean } })?.env?.DEV;
      if (isDev) console.warn(`[i18n] missing key "${key}" for locale "${currentLocale}"`);
    }
  }
  const template = active[key] ?? fallback[key] ?? String(key);

  if (!params) return template;

  return template.replace(/\{(\w+)\}/g, (match, name: string) => {
    const value = params[name];
    return value === undefined ? match : String(value);
  });
}
