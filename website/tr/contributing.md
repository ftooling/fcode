---
description: "fcode deposunu nasıl kuracağınızı, Rust ve belge kurallarını, yerel kontrolleri ve temiz bir değişikliğin nasıl hazırlanacağını öğrenin."
tagline: "Proje kurulumu, katkı kuralları ve tüm yerel kontroller nasıl çalıştırılır."
---

# Katkıda Bulunma

Durum: v1.0.10. fcode, AGPL-3.0-or-later altında geliştirilir. Katkıda bulunan sözleşmesi, ürünün tabi tutulduğu sözleşmenin aynısıdır: küçük değişiklikler, gerçek kanıt ve arkasında çalıştırılabilir bir komut olmadan hiçbir iddia yok.

Kanonik belge depodaki [`CONTRIBUTING.md`](https://github.com/ftooling/fcode/blob/main/CONTRIBUTING.md) dosyasıdır. Bu sayfa onun gezilebilir sürümüdür.

## Temel kurallar

- Dal başına tek atomik değişiklik. Asla `main` dalına push etmeyin: bir pull request açın.
- Kimlik bilgilerini, token'ları, özel anahtarları veya mutlak kullanıcı yollarını asla commit etmeyin.
- Yayımlanmış geçmişi asla yeniden yazmayın veya açık bir talimat olmadan force-push yapmayın.
- Yazar ve committer doğrulanmış bakımcı kimliğiyle eşleşir. Bot yok ve `Co-Authored-By` izi yok.
- Dahili taslak dosyalar, ham loglar ve kampanya defterleri Git dışında kalır.

Her kaynak ve betik dosyası şunu taşır:

```text
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Furkan Köykıran
```

## Kod değişmezleri

Bunlar tercih değil, `deny.toml`, test paketi veya inceleme tarafından uygulanır:

| Değişmez | Uygulama |
|---|---|
| Tüm tarih/saat işleri için `jiff`; `chrono` yasak | `cargo deny check` |
| Şema kilitleri ve aynı kaynak/özel IP doğrulamasıyla `rmcp >= 3.5.1` | şema kilidi testi |
| Depo okumaları ve worktree keşfi için `gix`; karmaşık yazmalar sistem `git` CLI'sında kalır | kod incelemesi |
| DECSET 2026 senkronize çıktılı `ratatui 0.30` | TUI testleri kaçış dizilerini doğrular |
| `winresource` yalnızca `[target.'cfg(windows)'.build-dependencies]` altında | `cargo deny` / manifest incelemesi |
| Windows yolları kanonikleştirme kullanır; kanonikleştirme reddedildiğinde sözcüksel yedek yok | politika regresyon testleri |
| Python veya LiteLLM çalışma zamanı bağımlılığı yok | `cargo deny` |
| Gizli sağlayıcı yedeği yok; rota değişikliği görünür olmalı | sağlayıcı testleri |

## Yerel kurulum

Depo, `rust-toolchain.toml` ile seçilen `stable` Rust araç zinciriyle derlenir; asgari desteklenen sürüm 1.90'dır (kök `Cargo.toml` içindeki `rust-version`).

Node.js 22+ (npm ile birlikte) ve pnpm de gerekir; CI, pnpm 10.15.0 sürümünü kullandığı için Node.js'u [nodejs.org](https://nodejs.org/) adresinden, pnpm'i [pnpm.io/installation](https://pnpm.io/installation) adresinden kurun.

```bash
rustup toolchain install stable
cargo install cargo-nextest cargo-deny cargo-xwin just
npm install -g lefthook
lefthook install

pnpm --dir apps/desktop install
pnpm --dir website install
```

npm `EACCES` hatası verirse, kendi sahip olduğunuz bir önek kullanın; örneğin `npm config set prefix ~/.local` komutunu çalıştırıp `~/.local/bin` dizinini `PATH` değişkeninize ekleyin ve `sudo` kullanmayın.

Sağlayıcı anahtarları isteğe bağlıdır ve yalnızca isteğe bağlı canlı testler için gereklidir:

```bash
export OPENAI_API_KEY=...
export ANTHROPIC_API_KEY=...
```

CI betikli aktarımlar ve gerçek SQLite journal'ları kullanır. Ağ erişimine ihtiyaç duymaz ve CI'ı yeşil yapmak için bir test asla atlanmamalıdır.

## Biçimlendirme ve düzenleyici kurulumu

Biçimlendirme depo `rustfmt.toml` dosyasıyla sabitlenir ve düzenleyici varsayılanları (satır sonu boşlukları, son satır sonu, satır sonları, girintileme) `.editorconfig` ile sabitlenir. Yerel düzenleyici varsayılanları yerine bu dosyalarla eşleşin:

```bash
cargo fmt --all
cargo fmt --all -- --check
```

Bir atomik değişiklikte ilgisiz kodu yeniden biçimlendirmeyin ve `fmt-check` kapısını atlamayın.

## Kapı

```bash
just ci
```

Bu sırayla şunları çalıştırır:

| Tarif | Komut |
|---|---|
| `fmt-check` | `cargo fmt --all -- --check` |
| `lint` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `test` | `cargo nextest run --workspace` |
| `deny` | `cargo deny check` |
| `win-check` | `cargo xwin check --workspace --target x86_64-pc-windows-msvc` |
| `desktop-check` | `pnpm --dir apps/desktop typecheck && test && build` |
| `website-check` | `pnpm --dir website install --frozen-lockfile && pnpm --dir website build` |
| `ci-hardening` | üç iş akışının tamamında `zizmor .github/workflows` ve `actionlint` |

Son satır `ALL LOCAL CI GATES PASSED` yazar. Her commit öncesi `just ci` çalıştırın; pre-commit kancası ve `fmt-check` öneri değil, kapıdır.

::: tip `website-check` ve lockfile
`website-check`, `pnpm --dir website install --frozen-lockfile` komutunu çalıştırır. `website/package.json` dosyasını değiştirirseniz yeniden oluşturulan `website/pnpm-lock.yaml` dosyasını aynı pull request içinde commit edin, aksi halde kapı başarısız olur.
:::

UI değişiklikleri için ayrıca şunu çalıştırın:

```bash
just visual-verify
```

Önce `just stage-win` komutunun Windows tarafında `fcode-desktop.exe` dosyasını bırakmasını gerektirir, ardından ekran görüntüsü kanıtı için gerçek pencereyi sürer.

## Belge yazma

- Belgeler yayımlanan davranışla eşleşmelidir. Asla inşa edilmemiş bir özelliği duyurmayın.
- Gösterilen her komut çalıştırdığınız bir komut veya `--help` tarafından yazdırılan bir komut olmalıdır.
- Kıyaslamalar yöntemlerini ve ortamlarını taşır, yoksa yayımlanmaz.
- Yeni davranış, pull request içinde bir test ve çalıştırılabilir kanıt gerektirir.

### Bu web sitesi

```bash
pnpm --dir website dev      # http://localhost:5173/
pnpm --dir website build    # website/.vitepress/dist
pnpm --dir website preview
```

Kaynak `website/` içinde yaşar. Sayfalar düz Markdown'dır; tema, `apps/desktop/src/styles/tokens.css` içindeki tasarım token'larıyla eşleşen `website/.vitepress/theme/` dizinidir.

`Docs` GitHub Actions iş akışı her `main` push'unda `website/**` derler ve `website/.vitepress/dist` çıktısını `https://ftooling.dev/fcode/` adresindeki GitHub Pages'e yayımlar.

### Wiki

```bash
scripts/sync-wiki.sh        # copies docs/wiki/*.md and pushes
```

`docs/wiki/` altındaki dosyaları düzenleyin, doğrudan GitHub wiki'sini asla düzenlemeyin: betik her çalıştırmada wiki'nin üzerine yazar. Bağlantılar GitHub wiki biçimini kullanır: `.md` son eki olmayan sayfa adları.

## Commit ve PR hijyeni

```text
feat(area): ...
fix(area): ...
docs(area): ...
```

Pre-commit kancası kimliği, hazırlanmış kampanya artifact'larını ve sır desenlerini denetler. Pull request açıklaması davranış değişikliğini, kanıtı ve bilinen sınırları belirtir.

## İnceleme

- Temiz bağlamlı bir gözden geçirici tam diff'i inceler.
- Her CRITICAL/HIGH bulgusunu düzeltin.
- MEDIUM bulgular ya açık bir takip işi ya da aynı pull request içinde bir düzeltme gerektirir.
- Güvenliğe duyarlı değişiklikler ikinci, bağımsız bir denetim gerektirir.

## Mimari kararlar

Bir değişiklik yeni bir crate veya aktarım eklediğinde ya da journal şemasını, sağlayıcı yönlendirmesini veya izin listesini, araç politikası sınırını ya da swarm protokolünü değiştirdiğinde `docs/adr/` altında bir ADR yazın. ADR'ler kısadır: bağlam, karar, sonuçlar, alternatifler.

## Güvenlik açığı bildirme

Genel bir issue açmayın. Bkz. [`SECURITY.md`](https://github.com/ftooling/fcode/blob/main/SECURITY.md) ve GitHub Private Vulnerability Reporting kullanın.

## Lisans

Katkıda bulunarak, katkınızın AGPL-3.0-or-later altında lisanslanmasını kabul edersiniz.
