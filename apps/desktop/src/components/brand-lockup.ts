// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Modular brand lockup and central wordmark markup.
//!
//! Each product ships a single integrated mark (for fcode the red-notched
//! `f`) paired with the crisp formal wordmark and tagline. The wordmark
//! strings come from `shared/brand-copy.json` so Desktop, TUI, website, and
//! the org site share one typo-free contract (`fcode` / `f*ckcode`).

import brandCopy from "../../../../shared/brand-copy.json";

export interface WordmarkCopy {
  formal: string;
  playful: string;
  org: string;
  orgPlayful: string;
}

const sharedWordmark = (brandCopy as { wordmark?: WordmarkCopy }).wordmark;

/** Canonical wordmark strings shared across every surface. */
export const WORDMARK: WordmarkCopy = {
  formal: sharedWordmark?.formal ?? "fcode",
  playful: sharedWordmark?.playful ?? "f*ckcode",
  org: sharedWordmark?.org ?? "ftooling",
  orgPlayful: sharedWordmark?.orgPlayful ?? "f*cktooling",
};

export interface ToolBrand {
  /** Product id used for data attributes and tests. */
  id: string;
  /** Display name, also used as the accessible label. */
  name: string;
  /** Short product descriptor. */
  tagline: string;
  /** Integrated product mark asset for dark surfaces. */
  mark: string;
  /** Integrated product mark asset for light surfaces. */
  markLight: string;
}

/** Product registry. Add a new entry to ship a new tool. */
export const TOOL_BRANDS: Record<string, ToolBrand> = {
  fcode: {
    id: "fcode",
    name: "fcode",
    tagline: "native coding-agent harness",
    mark: "/fcode-mark.svg",
    markLight: "/fcode-mark-light.svg",
  },
};

/** Stacked formal/playful wordmark markup with zero layout shift. */
export function renderWordmarkMarkup(words: Pick<WordmarkCopy, "formal" | "playful"> = WORDMARK): string {
  return `<span class="wordmark-stack"><span class="wordmark-face wordmark-formal" aria-hidden="true">${words.formal}</span><span class="wordmark-face wordmark-playful" aria-hidden="true">${words.playful}</span></span>`;
}

/** Canonical square product mark for dark and light surfaces. */
export function renderBrandMarkMarkup(size = 44, product = "fcode"): string {
  const brand = TOOL_BRANDS[product] ?? TOOL_BRANDS.fcode;
  return `<span class="brand-mark-stack" data-brand-logo="1"><img src="${brand.mark}" alt="" class="brand-mark brand-dark-only" data-brand="product-mark" width="${size}" height="${size}" decoding="async" /><img src="${brand.markLight}" alt="" class="brand-mark brand-light-only" data-brand="product-mark-light" width="${size}" height="${size}" decoding="async" /></span>`;
}

/** Render the sidebar lockup for a registered product. */
export function renderBrandLockup(product = "fcode"): string {
  const brand = TOOL_BRANDS[product] ?? TOOL_BRANDS.fcode;
  return `
    <img src="${brand.mark}" alt="" class="brand-mark brand-dark-only" data-brand="product-mark" width="26" height="26" />
    <img src="${brand.markLight}" alt="" class="brand-mark brand-light-only" data-brand="product-mark-light" width="26" height="26" />
    <div class="brand-copy">
      <span class="brand-line">
        <span class="brand-name wordmark" id="wordmark" role="button" tabindex="0" aria-pressed="false" aria-label="${brand.name}" data-formal="${WORDMARK.formal}" data-playful="${WORDMARK.playful}">${renderWordmarkMarkup()}</span>
      </span>
      <span class="brand-tag">${brand.tagline}</span>
    </div>`;
}

/** Mount the lockup into a host element. */
export function mountBrandLockup(host: HTMLElement, product = "fcode"): void {
  host.dataset.product = (TOOL_BRANDS[product] ?? TOOL_BRANDS.fcode).id;
  host.innerHTML = renderBrandLockup(product);
}
