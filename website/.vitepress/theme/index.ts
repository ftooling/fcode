// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { h } from 'vue'
import DefaultTheme from 'vitepress/theme'
import BrandWordmark from './BrandWordmark.vue'
import './custom.css'

export default {
  extends: DefaultTheme,
  Layout() {
    return h(DefaultTheme.Layout, null, {
      'nav-bar-title-after': () =>
        h(BrandWordmark, { formal: 'fcode', playful: 'f*ckcode' }),
    })
  },
  enhanceApp({ app }: { app: { component: (name: string, component: unknown) => void } }) {
    app.component('BrandWordmark', BrandWordmark)
  },
}
