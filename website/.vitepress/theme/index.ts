// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { defineComponent, h } from 'vue'
import { useData } from 'vitepress'
import DefaultTheme from 'vitepress/theme-without-fonts'
import BrandWordmark from './BrandWordmark.vue'
import EcosystemStrip from './EcosystemStrip.vue'
import HomePage from './HomePage.vue'
import LocaleSwitcher from './LocaleSwitcher.vue'
import ProductShowcase from './ProductShowcase.vue'
import SiteFooter from './SiteFooter.vue'
import SurfaceCards from './SurfaceCards.vue'
import './custom.css'
import './showcase.css'
import './home.css'
import './surfaces.css'

export default {
  extends: DefaultTheme,
  Layout: defineComponent({
    name: 'FcodeLayout',
    setup() {
      const { frontmatter, page } = useData()
      const navLocale = () => (page.value.relativePath?.startsWith('tr/') ? 'tr' : 'en')
      return () => {
        if (frontmatter.value.homeShowcase) return h(HomePage)
        return h(DefaultTheme.Layout, null, {
          // The navbar title anchor links to the locale home and owns brand
          // navigation; the stacked wordmark reveals f*ckcode with zero shift.
          'nav-bar-title-after': () =>
            h(BrandWordmark, { formal: 'fcode', playful: 'f*ckcode' }),
          'nav-bar-content-after': () => h(LocaleSwitcher, { locale: navLocale() }),
          'nav-screen-content-after': () => h(LocaleSwitcher, { locale: navLocale() }),
          'layout-bottom': () => h(SiteFooter),
        })
      }
    },
  }),
  enhanceApp({ app }: { app: { component: (name: string, component: unknown) => void } }) {
    app.component('BrandWordmark', BrandWordmark)
    app.component('ProductShowcase', ProductShowcase)
    app.component('SiteFooter', SiteFooter)
    app.component('SurfaceCards', SurfaceCards)
    app.component('EcosystemStrip', EcosystemStrip)
    app.component('LocaleSwitcher', LocaleSwitcher)
  },
}
