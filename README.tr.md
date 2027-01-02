<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/fcode-mark-light.svg" />
    <img src="assets/brand/fcode-mark.svg" width="68" alt="fcode" />
  </picture>
</p>

<h1 align="center">fcode</h1>

<p align="center">
  <a href="README.md">English</a> · <strong>Türkçe</strong> · <a href="docs/localized/README.fa.md">Farsça (fa)</a>
</p>

<p align="center">
  <a href="https://github.com/ftooling/fcode/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/ftooling/fcode?style=flat&label=release&color=e5484d" /></a>
  <a href="LICENSE"><img alt="AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-7dd3a8.svg" /></a>
</p>

fcode, Rust ile yazılmış açık kaynak, yerel öncelikli bir kodlama ajanıdır. Terminalde, masaüstü uygulaması olarak ya da düzenleyicinizden kullanın; oturumlarınız varsayılan olarak kendi makinenizde saklanır.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="website/public/demo/fcode-desktop-session-light.webp" type="image/webp" />
    <img src="website/public/demo/fcode-desktop-session-dark.webp" width="840" alt="fcode masaüstü oturumu acme-api içinde araç çağrısıyla Retry-After başlığı ekliyor; genişletilmiş bir dosya düzenleme farkı ve geçen testler görünüyor." loading="eager" decoding="async" />
  </picture>
</p>

## Kurulum

**Önerilen:** tek satırlık kurulum betiği. Linux ve macOS'ta `install.sh` için `curl`, `tar`, `awk` ve `sha256sum` ya da `shasum` gerekir ve yüklemeden önce SHA-256 toplamlarını denetler. Windows'ta `install.ps1` yerleşik `Get-FileHash` ve `Expand-Archive` komutlarını kullanır ve ek araç gerektirmez.

**Linux ve macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

<details>
<summary>Diğer kurulum yolları</summary>

**npm**

```bash
npm install -g @ftooling/fcode      # Linux x64/arm64 (glibc), macOS x64/arm64, Windows x64
```

**Homebrew (macOS, Linux)**

```bash
brew install ftooling/tap/fcode
```

**Scoop (Windows)**

```powershell
scoop bucket add fcode https://github.com/ftooling/scoop-bucket; scoop install fcode
```

**npx ile bir kez deneyin**

```bash
npx @ftooling/fcode
```

**Windows için masaüstü uygulaması**

Yükleyici [en son sürüm](https://github.com/ftooling/fcode/releases/latest) sayfasındadır. Henüz imzalı değildir; indirmeyi `SHA256SUMS.txt` ile doğrulayın.

**Kaynaktan**

Derleme adımları ve gereksinimler [başlangıç rehberinde](https://ftooling.dev/fcode/tr/getting-started#kaynaktan-kurulum) yer alır.

</details>

[SignPath.io](https://signpath.io/) tarafından sağlanan ücretsiz kod imzalama, sertifika [SignPath Foundation](https://signpath.org/) tarafından verilir.

SignPath Foundation fcode'u onayladı; test imzalama CI'ı etkindir ve üretim Authenticode imzalaması HSM sürüm sertifikası verildiğinde devreye girer. O zamana kadar sürümler imzasızdır ve `SHA256SUMS.txt` ile doğrulanır (bkz. [SECURITY.md](SECURITY.md)).

## İlk adımlar

```bash
fcode                # geçerli çalışma alanında etkileşimli TUI
fcode doctor         # ikilileri, veri dizinini ve sağlayıcı anahtarlarını denetle
fcode run "..."      # tek seferlik başsız çalıştırma
```

## Neler yapabilir

- **Küçük ve hızlı.** Rust ile yazıldı; Node.js, Python veya Electron yok. `fcode --version` 1.27 ms içinde yanıt verir ve arka plan daemon'u boşta 15 MiB kullanır.
- **Her yerde tek oturum.** Terminalde başlayın, masaüstü uygulamasında sürdürün. İkisi de aynı oturumu gösterir.
- **Geri alınabilir düzenlemeler.** fcode satırları okuduğundan beri değiştiyse düzenleme reddedilir ve `/undo` eski durumu geri getirir.
- **Komutlar sandbox içinde çalışır.** Linux'ta Landlock, macOS'ta Seatbelt, Windows'ta AppContainer. Sandbox makinenizde başlatılamazsa komut çalışmaz. (Uzak WSL ve SSH oturumlarında henüz sandbox yok.)
- **İstediğiniz model.** Ollama, LM Studio, llama.cpp ya da vLLM üzerinden yerel modeller veya `/connect` listesindeki bir sağlayıcı için kendi anahtarınız. fcode'un henüz konuşamadığı sağlayıcılar orada işaretlidir.
- **Birden fazla ajan.** `/swarm` bir plan yapar, bir eleştirmenin planı sorgulamasına izin verir ve ardından işi birkaç ajan arasında böler.
- **Risksiz deneyin.** `fcode run --worktree=try "..."` kendi depo kopyanızda çalışır. Herhangi bir şey uygulanmadan önce farkı okursunuz.
- **Genişletin.** Beceriler, eklentiler ve MCP sunucuları. Düzenleyiciler ACP üzerinden bağlanır.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="website/public/diagrams/architecture-light.svg" type="image/svg+xml" />
    <img src="website/public/diagrams/architecture-dark.svg" width="840" alt="Diyagram: CLI, TUI ve Masaüstü loopback HTTP ve SSE üzerinden tek bir fcode-daemon ve SQLite journal'ı paylaşır; MCP ve ACP ayrı stdio süreçleri olarak çalışır." loading="lazy" decoding="async" />
  </picture>
</p>

## Kıyaslamalar

v1.0.6 kanıtı ([çalıştırma 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809), [results.json](benchmarks/results.json)) halen son kaydedilmiş bazdır. Bir bakımcının `.github/workflows/benchmarks.yml` workflow'unu workflow dispatch ile manuel çalıştırıp, üretilen çıktılarını commit etmesi ve yayınlanan benchmark sayfalarını render edilen çıktıdan güncellemesi gerekir; aksi halde `benchmarks/results.json` ve harness JSON yenilenmez: Ubuntu'da 1.27 ms sıcak `fcode --version` açılışı (Windows'ta 30.92 ms), aynı komut için 4.1 MiB tepe RSS, 46.269 `LINE#HASH` düzenleme/s ve Hermes Harness-Bench'te 7/7 (100.0%). Tam tablolar ve sınırlar: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

<details>
<summary>fcode nasıl karşılaştırılır (üst kaynak belgeler 2026-12-23 tarihinde denetlendi; ölçülen CLI sürümleri 51396888809 çalıştırmasından ve results.json dosyasından)</summary>

| Araç | Çalışma zamanı | Yüzeyler | Sağlayıcılar | Düzenlemeler ve çoklu ajan | Protokoller |
|---|---|---|---|---|---|
| **fcode** | Yerel Rust | CLI, TUI, Tauri v2 Masaüstü | 330+ (`/connect`), yerel yoklamalar, Vertex AI ADC, açık izin listesi | `LINE#HASH` çapaları + `/swarm` dosya kilitleri | MCP istemci/sunucu, ACP v1/v2, OTLP |
| **Claude Code** | Yerel ikili dosya (npm yükleyicisi; Node çalışma zamanı yok) | CLI, IDE uzantıları, Masaüstü uygulaması | Anthropic, Bedrock, Vertex AI (ADC), Foundry | Dize değiştirme + geri sarma kontrol noktaları; alt ajanlar / Agent Teams | CLAUDE.md, MCP, Agent SDK (adaptörle ACP) |
| **OpenAI Codex** | Rust (yerel ikili dosya; npm sarmalayıcısı) | CLI, Masaüstü uygulaması, IDE uzantısı | OpenAI, Vertex AI (ADC), Bedrock, özel Responses sağlayıcıları, yerel Ollama/LM Studio | Yama uygulama + git diff + sandbox; alt ajanlar | AGENTS.md, MCP (adaptörle ACP) |
| **OpenCode** | TypeScript (Bun) + Rust masaüstü | TUI, Masaüstü, CLI, IDE/ACP | `models.dev` (`/connect`), yerel Ollama/LM Studio/vLLM, Vertex AI ADC | Okuma/düzenleme + diff; build/plan ajanları + alt ajanlar | AGENTS.md, LSP, MCP, ACP v1 |
| **Cline** | TypeScript (Node/Bun) | VS Code, JetBrains, CLI, Tauri masaüstü | Vertex AI + yerel Ollama/LM Studio dahil büyük bulutlar | Diff'ler + kontrol noktaları; alt görevler + çoklu ajan takımları | `.clinerules`, beceriler, MCP, ACP |
| **Goose** | Rust çekirdeği + Electron masaüstü | CLI, Masaüstü, ACP sunucusu | Vertex AI + yerel Ollama/süreç içi yerel dahil 85+ sağlayıcı | Onay modları + araç izinleri; alt ajanlar + tarifler | `.goosehints`, MCP-native, ACP |
| **Continue** | TypeScript (depo salt okunur, son 2.0.0) | VS Code, JetBrains, CLI | `config.yaml` sağlayıcıları | Otomatik tamamlama + uygulama; IDE ajan modu + CLI | Bağlam sağlayıcıları, MCP |
| **Zed Agent** | Yerel Rust | Zed IDE | Zed / BYOK / yerel | Düzenleyici tampon incelemesi; düzenleyici thread'leri | ACP, MCP |
| **Gemini CLI** | Node.js / TypeScript | Terminal CLI, ACP | Google Gemini + Vertex AI (ADC/anahtar) | Araç güdümlü düzenlemeler / shell | MCP, ACP |
| **Aider** | Python CLI | Terminal CLI | LiteLLM | Arama/değiştirme + otomatik commit'ler; mimar/düzenleyici + depo haritası | Yalnızca depo haritası (MCP/ACP yok) |
| **pingdotgg/t3code** (control plane) | Electron + Node.js/TypeScript | Web ve mobil yönetim arayüzü, `t3` CLI | Harici agent CLI'ları ve ACP sağlayıcıları yönlendirir; tek başına model döngüsü yok | Düzenlemeleri ve araçları yönlendirilmiş agent'lara devreder; çok agent orchestration | ACP ve harici agent CLI orchestration |

Ölçülen CLI sürümleri [51396888809 çalıştırmasından](https://github.com/ftooling/fcode/actions/runs/51396888809) ve [results.json](benchmarks/results.json) dosyasından gelir. `pingdotgg/t3code` (surum 0.1.18, MIT) ayrı bir `category: "control_plane"` kaydı olarak güncellenmiş benchmark script'leri tarafından bir sonraki çalışmada üretilir; henüz committed schema 1 `results.json` içinde bulunmadır; kaydedildiğinde tek başına agent CLI bileşiminden hariç tutulur. MIT lisansı geçerlidir; atıf tamamen fikri yasal bir kayıttır, T3 Tools, Inc. ile bağlantılı değildir ve T3 markası yoktur. Web ve mobil UX yetkinliği, fcode'in şu anda gerisinde olduğu alanlardadır.

</details>

## Belgeler ve güvenlik

- Rehberler: [Türkçe](https://ftooling.dev/fcode/tr/) · [English](https://ftooling.dev/fcode/) · [Mimari](docs/ARCHITECTURE.md) · [Yol Haritası](docs/ROADMAP.md) · [Standartlar](docs/STANDARDS.md) · [Sağlayıcılar](docs/PROVIDERS.md) · [Swarm](docs/SWARM.md) · [MCP ve ACP](docs/MCP_AND_ACP.md)
- [Katkıda Bulunma](CONTRIBUTING.md) · [Lisanslama](LICENSING.md) · [Güvenlik](SECURITY.md); özel bildirimler GitHub Private Vulnerability Reporting veya `security@ftooling.dev` üzerinden.

## Lisans

[AGPL-3.0-or-later](LICENSE). Copyright (C) 2026 Furkan Köykıran.
