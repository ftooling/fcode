// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import brandCopy from "../../../../shared/brand-copy.json";
import en from "./en.json";
import fa from "./fa.json";
import tr from "./tr.json";

export type Locale = "en" | "tr" | "fa";
export type LocaleDirection = "ltr" | "rtl";
export type TranslationKey = keyof typeof en;

export interface LocaleOption {
  readonly code: Locale;
  readonly label: string;
  readonly dir: LocaleDirection;
}

export const LOCALE_OPTIONS: readonly LocaleOption[] = [
  { code: "en", label: "English", dir: "ltr" },
  { code: "tr", label: "Türkçe", dir: "ltr" },
  { code: "fa", label: "فارسی", dir: "rtl" },
];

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

const dictionaries: Record<Locale, Dictionary> = {
  en: mergeBrandCopy(en as unknown as Dictionary, "en"),
  tr: mergeBrandCopy(tr as unknown as Dictionary, "tr"),
  fa: mergeBrandCopy(fa as unknown as Dictionary, "fa"),
};

type Dictionary = Record<string, string>;

export function isLocale(value: unknown): value is Locale {
  return typeof value === "string" && Object.hasOwn(dictionaries, value);
}

export function getLocaleDirection(locale: Locale = currentLocale): LocaleDirection {
  return LOCALE_OPTIONS.find((option) => option.code === locale)?.dir ?? "ltr";
}

function applyDocumentLocale(locale: Locale): void {
  if (typeof document === "undefined") return;
  document.documentElement.lang = locale;
  document.documentElement.dir = getLocaleDirection(locale);
}

function readInitialLocale(): Locale {
  if (typeof localStorage === "undefined") return "en";
  const stored = localStorage.getItem(STORAGE_KEY);
  return isLocale(stored) ? stored : "en";
}

let currentLocale: Locale = readInitialLocale();

applyDocumentLocale(currentLocale);

export function getLocale(): Locale {
  return currentLocale;
}

export function setLocale(locale: Locale, persist = true): void {
  currentLocale = locale;

  applyDocumentLocale(locale);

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
