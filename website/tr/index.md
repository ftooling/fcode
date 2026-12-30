---
layout: home
homeShowcase: true
title: fcode
previewTitle: "Rust ile yazılmış açık kaynak kodlama ajanı"
titleTemplate: açık kaynak kodlama ajanı
description: "fcode, Rust ile yazılmış açık kaynak, yerel öncelikli bir kodlama ajanı: terminal, masaüstü uygulaması, CLI ve MCP tek bir yerel servisi paylaşır."
tagline: "Terminalinde ve masaüstünde tek bir kodlama ajanı."
---

# fcode

Bilgisayarında yaşayan kodlama ajanı. Açık kaynak, Rust ile yazıldı. Terminalde ya da masaüstü uygulamasında kullan. [Belgeleri oku](./getting-started.md).

## Kurulum

**Linux ve macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

**Ya da paket yöneticisi**

```bash
npm install -g @ftooling/fcode      # Linux and macOS (x64, arm64), Windows (x64)
brew install ftooling/tap/fcode     # macOS, Linux
scoop bucket add fcode https://github.com/ftooling/scoop-bucket; scoop install fcode   # Windows
```

Kurulum yapmadan deneyin: `npx @ftooling/fcode`.

## Terminalde başla, masaüstünde bitir.

Terminalde başla, masaüstünde devam et. İkisi de aynı oturumu gösterir; istediğin an geçiş yapabilirsin.

![fcode terminal uygulaması karşılama ekranını ve oturum istemini gösteriyor](/demo/tui-welcome.png)

![fcode masaüstü uygulaması oturum çalışma alanı ve denetim matrisini gösteriyor](/demo/desktop-dark.png)

[Masaüstü uygulaması](./desktop.md)

## Az önce değiştirdiğin satırın üstüne yazamaz.

Bu, satır düzenlemeleri için de geçerli. fcode yazmadan önce satır numarasını ve hash değerini denetler; `/undo` son değişikliği geri alır.

```text
ajan gördü  12#173e4451| let retries = 3;
dosyada     12#a81c1972| let retries = 5;
sonuç       stale anchor
$ /undo
```

[CLI ve TUI](./cli-tui.md)

## Komutlar sandbox içinde çalışır.

Bu, yerel oturumlar için geçerli: Linux'ta Landlock, macOS'ta Seatbelt, Windows'ta AppContainer. Sandbox başlatılamazsa komut çalışmaz; uzak WSL ve SSH oturumlarında henüz sandbox yok.

- projen: izinli
- `~/.ssh`: engelli
- sistem araçları: izinli

[Güvenlik modeli](./security.md)

## İstediğin modeli kullan.

Ollama, LM Studio, llama.cpp ya da vLLM'i yerel olarak çalıştır; Anthropic, OpenAI veya Gemini'ye kendi anahtarınla bağlan.

Ollama, LM Studio, llama.cpp, vLLM, Anthropic, OpenAI, Gemini.

[Sağlayıcılar](./providers.md)

## Küçük ve hızlı

`fcode --version` Ubuntu'da 1.27 ms yanıt verir, boşta bekleyen daemon 15.1 MiB bellek kullanır. [Kıyaslamalar sayfasına](./benchmarks.md) ve [results.json](https://github.com/ftooling/fcode/blob/main/benchmarks/results.json) dosyasına bak.

Ek paketler: [fsecurity](https://github.com/ftooling/fsecurity) (kapsamı sınırlı güvenlik denetimleri ve SARIF raporları), [fmath](https://github.com/ftooling/fmath) (kesin matematik ve Lean 4 kanıt kontrolleri), [freverse](https://github.com/ftooling/freverse) (ELF, PE ve Mach-O ikilileri için statik analiz).

Sonraki: [Başlangıç](./getting-started.md), [GitHub](https://github.com/ftooling/fcode), [Sürümler](https://github.com/ftooling/fcode/releases).
