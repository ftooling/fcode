---
description: "Her sayının arkasındaki ortam, yöntem ve uyarılarla birlikte ölçülen açılış süresini, bellek kullanımını, ikili boyutu ve kıyaslama sonuçlarını inceleyin."
tagline: "Ölçülen açılış süresi, bellek kullanımı, ikili boyut ve kodlama ajanı kıyaslama sonuçları."
---

# Kıyaslamalar

Bu sayfadaki her sayı, bu depodaki kodun sürüm derlemesinden, GitHub tarafından barındırılan çalıştırıcılarda, yalıtılmış geçici bir `HOME` / `USERPROFILE` dizini içinde tek bir CI işinde ölçüldü. `fcode` ve kurulabilir her CLI rakibi birlikte ölçüldü; kullanılamayan araçlar `N/A (not installed)` veya `N/A (install failed)` olarak işaretlendi ve asla tahmin edilmedi.

::: info Ölçüm künyesi
v1.0.10 üzerinde henüz bir kıyaslama çalıştırması kaydedilmedi. Aşağıdaki rakamlar v1.0.6 (`benchmarks/results.json`) üzerinde CI [çalıştırma 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809) içinde, aşağıdaki çalıştırıcılarda kaydedildi (commit `e1b15f2`, 2026-12-23T17:46:35Z). Bu sayfadaki hiçbir sayı projeksiyon değildir.
:::

## Ortam

| Alan | Ubuntu çalıştırıcı | Windows çalıştırıcı |
|---|---|---|
| Çalıştırıcı | `ubuntu-latest (GitHub-hosted)` | `windows-latest (GitHub-hosted)` |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)` | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Zamanlayıcı | `hyperfine 2.0.0` | .NET `Stopwatch` |
| Oluşturulma | 2026-12-23T17:46:35Z | 2026-12-23T17:54:00Z |

Yeniden üretin:

```bash
scripts/bench-compare.sh benchmarks/results.json
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench-compare-windows.ps1 -BinDir target\release -OutPath benchmarks\results-windows.json
```

Ham kanıt, her örnek dahil: `benchmarks/results.json` ve `benchmarks/harness-bench-v1.0.6.json`.

## Çok rakipli başlatma ve ayak izi

`opencode`, `claude`, `codex`, `gemini` ve `aider` mevcut oldukları yerlerde aynı işte çalıştırıcıya kuruldu. Sıcak başlatma Ubuntu'da hyperfine (3 ısınma / 10 çalıştırma) ve Windows'ta .NET `Stopwatch` kullanır; soğuk başlatma ısınma olmadan 5 çalıştırma kullanır.

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/benchmarks-chart-dark-tr-phone.svg" width="360" height="456" />
    <img src="/diagrams/benchmarks-chart-dark-tr.svg" width="720" height="380" alt="Ubuntu üzerinde --version tepe RSS grafiği, v1.0.6 (MiB): fcode 4.1, claude 40.8, codex 49.7, aider 75.8, opencode 89.1 ve gemini 213.6; fcode kırmızıyla vurgulanmıştır." loading="lazy" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/benchmarks-chart-light-tr-phone.svg" width="360" height="456" />
    <img src="/diagrams/benchmarks-chart-light-tr.svg" width="720" height="380" alt="Açık temada Ubuntu üzerinde --version tepe RSS grafiği, v1.0.6 (MiB): fcode 4.1, claude 40.8, codex 49.7, aider 75.8, opencode 89.1 ve gemini 213.6; fcode kırmızıyla vurgulanmıştır." loading="lazy" decoding="async" />
  </picture>
  <figcaption>Ubuntu'da on sıcak --version çalıştırmasının medyan tepe RSS değeri, v1.0.6 CI (düşük olan daha iyi).</figcaption>
</figure>

| Araç | Ubuntu `--version` sıcak | Windows `--version` sıcak | Ubuntu tepe RSS | Soğuk `--version` (Ubuntu) | İkili dosya (Ubuntu / Windows) |
|---|---:|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 30.92 ms | 4.1 MiB | 1.33 ms | 26.6 MB / 19.8 MB |
| `opencode` | 105.09 ms | 174.26 ms | 89.1 MiB | 103.21 ms | 270.5 MB / 272.6 MB |
| `claude` | 11.66 ms | 47.24 ms | 40.8 MiB | 11.46 ms | 326.4 MB / 328.5 MB |
| `codex` | 42.10 ms | 110.67 ms | 49.7 MiB | 42.40 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1665.54 ms | 2424.75 ms | 213.6 MiB | 1661.34 ms | 0.0 MB / 0.0 MB |
| `aider` | 823.50 ms | 1202.65 ms | 75.8 MiB | 838.40 ms | 0.0 MB / 0.1 MB |

## Tam sıcak ve soğuk başlatma tabloları

### Sıcak başlatma medyanı

| Araç | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 1.26 ms | 30.92 ms | 31.04 ms |
| `opencode` | 105.09 ms | 104.13 ms | 174.26 ms | 156.02 ms |
| `claude` | 11.66 ms | 41.12 ms | 47.24 ms | 90.18 ms |
| `codex` | 42.10 ms | 42.19 ms | 110.67 ms | 110.54 ms |
| `gemini` | 1665.54 ms | 1711.92 ms | 2424.75 ms | 2438.70 ms |
| `aider` | 823.50 ms | 843.24 ms | 1202.65 ms | 1244.53 ms |

### Soğuk başlatma medyanı

| Araç | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.33 ms | 1.31 ms | 30.38 ms | 31.26 ms |
| `opencode` | 103.21 ms | 105.94 ms | 155.01 ms | 156.41 ms |
| `claude` | 11.46 ms | 41.15 ms | 47.28 ms | 88.64 ms |
| `codex` | 42.40 ms | 43.39 ms | 103.09 ms | 107.96 ms |
| `gemini` | 1661.34 ms | 1680.12 ms | 2433.10 ms | 2435.51 ms |
| `aider` | 838.40 ms | 842.56 ms | 1198.65 ms | 1220.17 ms |

### Kurulu ayak izi (ikili dosya / paket)

| Araç | Sürüm (Ubuntu) | Ubuntu ikili | Ubuntu paket | Sürüm (Windows) | Windows ikili | Windows paket |
|---|---|---:|---:|---|---:|---:|
| `fcode` | 1.0.6 | 26.6 MB | 26.6 MB | 1.0.6 | 19.8 MB | 19.8 MB |
| `opencode` | opencode v2.6.4 | 270.5 MB | 270.5 MB | opencode v2.6.4 | 272.6 MB | 272.6 MB |
| `claude` | 2.1.357 (Claude Code) | 326.4 MB | 326.7 MB | 2.1.357 (Claude Code) | 328.5 MB | 657.2 MB |
| `codex` | codex-cli 0.180.0 | 0.0 MB | 436.4 MB | codex-cli 0.180.0 | 0.0 MB | 515.2 MB |
| `gemini` | 0.74.1 | 0.0 MB | 126.1 MB | 0.74.1 | 0.0 MB | 135.4 MB |
| `aider` | aider 0.86.2 | 0.0 MB | 649.2 MB | aider 0.86.2 | 0.1 MB | 607.8 MB |

Bunlar tek süreçli CLI ölçümleridir, her özelliğin aynı gecikmeye sahip olduğu iddiası değildir.

## fcode iç ölçümleri

| Ölçüm | Ubuntu çalıştırıcı | Windows çalıştırıcı |
|---|---:|---:|
| Daemon RSS, boşta | 15.1 MiB | N/A |
| Daemon RSS, 10 oturum | 16.1 MiB | N/A |
| Hash okuma, 20k satır | 2.00 ms | 2.05 ms |
| 200 atomik LINE#HASH düzenlemesi | 4.32 ms | 6.61 ms |
| Hash düzenleme aktarım hızı | 46,269 düzenleme/s | 30,276 düzenleme/s |
| Depo arama medyanı | 38.90 ms | 1.75 ms |
| Süreç içi MCP dağıtım medyanı | 0.42 ms | N/A |
| SQLite WAL + sqlite-vec + FTS5 RRF (`k=60`) medyanı | 2.72 ms | N/A |
| Hermes Harness-Bench | 7/7 (100.0%) 5.03 ms içinde | N/A |

Hibrit sorgu, sqlite-vec v0.1.9 ile 1,000 dizinlenmiş olay ve 100 örnek kullandı. MCP rakamı 500 süreç içi çağrı kullandı. Daemon RSS veya araç gecikmesine hiçbir model çıkarımı dahil değildir.

## Mimari ve özellik karşılaştırması

| Araç | Çalışma zamanı | Yüzeyler | Sağlayıcı kataloğu | Düzenleme güvenliği | Çoklu ajan / worktree'ler | Bellek / MCP / ACP |
|---|---|---|---|---|---|---|
| **fcode** | Yerel Rust | CLI, TUI, Tauri v2 Masaüstü | 330+ (`/connect`), yerel yoklamalar, Vertex AI ADC, açık izin listesi | `LINE#HASH` çapaları + kontrol noktaları | Yerleşik `/swarm` + dosya kilitleri | CoALA SQLite + MCP istemci/sunucu + ACP v1/v2 |
| **Claude Code** | Yerel ikili dosya (npm yükleyicisi; Node çalışma zamanı yok) | CLI, IDE uzantıları, Masaüstü uygulaması | Anthropic, Bedrock, Vertex AI (ADC), Foundry | Dize değiştirme + geri sarma kontrol noktaları | Alt ajanlar / Agent Teams | `CLAUDE.md` + MCP + Agent SDK (adaptör ile ACP) |
| **OpenAI Codex** | Rust (yerel ikili dosya; npm sarmalayıcısı) | CLI, Masaüstü uygulaması, IDE uzantısı | OpenAI, Vertex AI (ADC), Bedrock, özel responses sağlayıcıları, yerel Ollama/LM Studio | Yama uygulama + git diff + sandbox | Alt ajanlar + bulut/yerel thread'ler | `AGENTS.md` + MCP (adaptör ile ACP) |
| **OpenCode** | TypeScript (Bun) + Rust masaüstü | TUI, Masaüstü, CLI, IDE/ACP | `models.dev` (`/connect`), yerel Ollama/LM Studio/vLLM, Vertex AI ADC | Okuma/düzenleme + diff | Build/plan ajanları + alt ajanlar | `AGENTS.md` + LSP + MCP + ACP v1 |
| **Cline** | TypeScript (Node/Bun) | VS Code, JetBrains, CLI, Tauri masaüstü | Vertex AI + yerel Ollama/LM Studio dahil büyük bulutlar | Diff'ler + kontrol noktaları | Alt görevler + çoklu ajan takımları | `.clinerules` + beceriler + MCP + ACP |
| **Goose** | Rust çekirdeği + Electron (TypeScript) masaüstü | CLI, Masaüstü, ACP sunucusu | Vertex AI, yerel Ollama/süreç içi yerel dahil 85+ sağlayıcı | Onay modları + araç izinleri | Alt ajanlar + tarifler | `.goosehints` + MCP-native + ACP |
| **Continue** | TypeScript (depo salt okunur, son 2.0.0) | VS Code, JetBrains, CLI | `config.yaml` sağlayıcıları | Otomatik tamamlama + uygulama | IDE ajan modu + CLI | Bağlam sağlayıcıları + MCP |
| **Zed Agent** | Yerel Rust | Zed'e yerleşik | Zed / BYOK / yerel | Düzenleyici tampon incelemesi | Düzenleyici thread'leri + ACP istemcileri | Zed bağlamı + MCP + ACP |
| **Gemini CLI** | Node.js / TypeScript | Terminal CLI, ACP | Google Gemini + Vertex AI (ADC/anahtar) | Araç güdümlü düzenlemeler / shell | Oturum iş akışları | MCP + ACP |
| **Aider** | Python CLI | Terminal CLI | LiteLLM | Arama/değiştirme + otomatik commit'ler | Mimar/düzenleyici + depo haritası | Yalnızca depo haritası (MCP/ACP yok) |

Bu tablodaki notlar, 2026-12-23 tarihinde üst kaynak belgeleri ve genel depolara karşı denetlendi:

- Ölçülen CLI sürümleri yukarıdaki 2026-12-23 v1.0.6 kanıtıdır (`opencode` v2.6.4, Claude Code 2.1.357, Codex CLI 0.180.0, Gemini CLI 0.74.1, Aider 0.86.2). Güncel sürümler sık sık değişir; eşleştirilmiş aynı çalıştırıcı sayıları kıyaslama iddiası olarak kalır. `0.0 MB` ikili hücresi ince bir başlatıcı veya npm shim'idir; çalışma zamanı ayak izi tablosunda gösterilen kurulu paket ağacında yaşar.
- Continue'un genel deposu son 2.0.0 sürümünden sonra salt okunurdur.
- Claude Code ve Codex, ACP'yi harici `claude-acp` ve `codex-acp` adaptörleri aracılığıyla sunar; OpenCode, Cline, Goose, Gemini CLI ve fcode ACP'yi doğal olarak konuşur. Yalnızca fcode hem kararlı ACP v1 hem de önizleme v2'yi birlikte duyurur.
- Claude Code'un kurulu ikili dosyası artık Node.js çağırmaz; Node.js yalnızca eski npm kurulum yolu için gereklidir.
- OpenCode V2, Rust masaüstü istemcili bir TypeScript sunucusu ve Bun araçları kullanır; Rust CLI/TUI'si (`opencode-native`) henüz yayımlanmamıştır.

## Yöntem ve uyarılar

- Her araç aynı geçici GitHub tarafından barındırılan CI işinde, aynı işletim sistemi ve dosya sisteminde, yalıtılmış geçici bir `HOME` / `USERPROFILE` dizini içinde çalıştı. Hiçbir geliştirici iş istasyonu işin içinde değildir.
- Sıcak başlatma 3 ısınma ve 10 çalıştırma kullanır; soğuk başlatma ısınma olmadan 5 çalıştırma kullanır. Ubuntu hyperfine, Windows tepe çalışma kümesi yoklamasıyla .NET `Stopwatch` kullanır.
- `peak_rss_bytes`, CLI `--version` sürecinin tepe RSS'idir (Windows'ta npm shim'leri gerçek çalışma zamanı giriş noktasına çözülür ve ince başlatıcı stub'ları alt süreç ağaçları boyunca örneklenir), bir daemon boşta RSS iddiası değildir.
- Eksik araçlar JSON ve tablolarda dürüstçe `installed:false` / `N/A (not installed)` / `N/A (install failed)` olarak kaydedilir; hiçbir pazarlama rakamı ikame edilmez.
- Çalıştırıcılar paylaşılan, dalgalı kapasiteli bulut VM'leridir. Mutlak sayılar çalıştırıcı nesliyle değişir; eşleştirilmiş aynı çalıştırıcı karşılaştırması iddiadır.
- Mikro kıyaslamalar yalnızca adlandırılan kod yollarını ölçer ve model çıkarım gecikmesini hariç tutar.
