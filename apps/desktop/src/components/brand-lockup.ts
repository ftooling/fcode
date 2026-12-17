// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Modular brand lockup.
//!
//! Each product ships a single integrated mark (for fcode the red-notched
//! `f`) paired with a static wordmark and tagline. Future tools such as fsec
//! register their own integrated mark; no extra emblem layers are rendered,
//! so the sidebar never stacks triple icons.

export interface ToolBrand {
  /** Product id used by data attributes and tests. */
  id: string;
  /** Display name, also used as the static accessible label. */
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

/** Render the sidebar lockup for a registered product. */
export function renderBrandLockup(product = "fcode"): string {
  const brand = TOOL_BRANDS[product] ?? TOOL_BRANDS.fcode;
  return `
    <img src="${brand.mark}" alt="" class="brand-mark brand-dark-only" data-brand="product-mark" width="26" height="26" />
    <img src="${brand.markLight}" alt="" class="brand-mark brand-light-only" data-brand="product-mark-light" width="26" height="26" />
    <div class="brand-copy">
      <span class="brand-line">
        <span class="brand-name" id="wordmark" role="img" aria-label="${brand.name}">${brand.name}</span>
      </span>
      <span class="brand-tag">${brand.tagline}</span>
    </div>`;
}

/** Mount the lockup into a host element. */
export function mountBrandLockup(host: HTMLElement, product = "fcode"): void {
  host.dataset.product = (TOOL_BRANDS[product] ?? TOOL_BRANDS.fcode).id;
  host.innerHTML = renderBrandLockup(product);
}
