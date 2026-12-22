// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { h } from 'vue'
import DefaultTheme from 'vitepress/theme-without-fonts'
import BrandWordmark from './BrandWordmark.vue'
import './custom.css'

export default {
  extends: DefaultTheme,
  Layout() {
    return h(DefaultTheme.Layout, null, {
      // The navbar title anchor links to /fcode/ and owns brand navigation;
      // the stacked wordmark reveals f*ckcode on hover/focus with zero shift.
      'nav-bar-title-after': () =>
        h(BrandWordmark, { formal: 'fcode', playful: 'f*ckcode' }),
    })
  },
  enhanceApp({ app }: { app: { component: (name: string, component: unknown) => void } }) {
    app.component('BrandWordmark', BrandWordmark)
  },
}
