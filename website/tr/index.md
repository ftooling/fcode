---
layout: home
homeShowcase: true
title: fcode
previewTitle: "Rust ile yazılmış açık kaynak kodlama ajanı"
titleTemplate: yerel kodlama ajanı harness'ı
description: "fcode, Rust ile yazılmış açık kaynak, yerel öncelikli bir kodlama ajanı: terminal, masaüstü uygulaması, CLI ve MCP tek bir yerel servisi paylaşır."
tagline: "Tüm arayüzler kendi makinenizdeki tek bir yerel servisi kullanır."
---

# fcode

Rust ile yazılmış açık kaynak kodlama ajanı. Tek yerel daemon terminal arayüzüne, masaüstü uygulamasına, CLI'ya ve MCP istemcilerine hizmet eder. [Belgeleri okuyun](./getting-started.md).

## Kurulum

macOS / Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

Windows:

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

## Tek oturum, terminal ve masaüstü

Terminalde başlayın, masaüstü uygulamasında devam edin. İkisi de aynı oturumu gösterir.

![Diyagram: CLI, TUI ve Masaüstü tek bir daemon ve SQLite günlüğünü paylaşır](/diagrams/architecture-dark-tr.svg)

[Masaüstü uygulaması](./desktop.md)

## Reddedilebilen veya geri alınabilen düzenlemeler

fcode satırları okuduktan sonra satırlar değiştiyse düzenleme reddedilir; `/undo` eski durumu geri getirir.

![fcode masaüstü oturumu, transkript ve denetimler](/demo/card/desktop-sessions.webp)

[CLI ve TUI](./cli-tui.md)

## Komutlar sandbox içinde çalışır

Linux'ta Landlock, macOS'ta Seatbelt, Windows'ta AppContainer. Sandbox başlatılamazsa komut çalışmaz. Uzak WSL ve SSH oturumlarında henüz sandbox yok.

![Diyagram: her araç çağrısının politika ve sandbox adımları](/diagrams/tool-call-path-dark-tr.svg)

[Güvenlik modeli](./security.md)

## Yerel modeller veya kendi anahtarınız

Ollama, LM Studio, llama.cpp ya da vLLM ile yerel modeller kullanın veya `/connect` listesinden bir sağlayıcıya kendi anahtarınızla bağlanın.

![fcode masaüstü Ayarlar merkezi](/demo/desktop-settings.webp)

[Sağlayıcılar](./providers.md)

## Küçük ve hızlı

`fcode --version` Ubuntu'da 1.27 ms yanıt verir, boşta bekleyen daemon 15.1 MiB kullanır. [Kıyaslamalar sayfasına](./benchmarks.md) ve [results.json](https://github.com/ftooling/fcode/blob/main/benchmarks/results.json) dosyasına bakın.

Ek paketler: [fsecurity](https://github.com/ftooling/fsecurity), [fmath](https://github.com/ftooling/fmath), [freverse](https://github.com/ftooling/freverse).

Sonraki: [Başlangıç](./getting-started.md), [GitHub](https://github.com/ftooling/fcode), [Sürümler](https://github.com/ftooling/fcode/releases).
