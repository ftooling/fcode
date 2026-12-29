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

Yerel kodlama ajanı harness'ı. İnsan niyeti girer, doğrulanmış yazılım değişikliği çıkar. Ratatui terminal, Tauri v2 masaüstü uygulaması, headless CLI, MCP, ACP ve yerleşik `/swarm` orkestrasyonunun arkasında tek bir olay kaynaklı Rust daemon bulunur. Sürüm v1.0.10.

## Tek motor, her ön yüz

- **Olay kaynaklı daemon:** SQLite WAL journal'ı, tek yazıcı; CLI, TUI, Masaüstü, ACP ve MCP istemcileri tarafından paylaşılır.
- **İşletim sistemine özgü sandbox:** yerel shell komutları için güvenli tarafta kalıp reddeden (fail-closed) bir yardımcının arkasında Linux Landlock, macOS Seatbelt ve Windows AppContainer.
- **Sıfır yapılandırmayla başlatma, 330 sağlayıcı:** mevcut ortam anahtarları ve yerel loopback sunucuları ilk başlatmada kaydolur; `/connect` kataloğu arar. Her rota açıkça belirtilir ve listede olmayan bir model `ModelNotAllowed` hatasıyla başarısız olur.
- **Yerleşik swarm:** orkestratör, planlayıcı, eleştirmen ve dosya kilidi çakışma veriyolu ile eleştirmen vetosuna sahip worktree çalışanları.
- **Yalnızca Rust çalışma zamanı:** Python, LiteLLM, Node veya Electron yok. `jiff`, `rmcp`, `gix`, `ratatui 0.30`, SQLite ve Tauri v2 tek bir Cargo çalışma alanında.

## v1.0.10'da yeni

- **Linux'ta süreç grubu sonlandırma düzeltmesi:** Ubuntu 24.04'te procps 4.0.4, bir MCP sunucusu kapandığında veya bir eklenti komutu zaman aşımına uğradığında fcode 1.0.5 ile 1.0.9'un aynı kullanıcının diğer süreçlerini sonlandırmasına neden olabiliyordu. Süreç grubu sonlandırma artık pid 0 ve 1'i reddeden tek bir paylaşılan `fcode-winjob::kill_process_group` yardımcısı aracılığıyla çekirdeğin `kill` sistem çağrısını kullanıyor; böylece MCP istemcisinin kapanması/bırakılması ve eklenti komutu zaman aşımı yalnızca alt sürecin kendi süreç grubuna sinyal gönderiyor; zaman aşımı sonlandırması alt süreç toplandıktan sonra bir süreç grubuna sinyal göndermiyor.
- **Windows daemon için gizli konsol:** Masaüstü daemon'u gizli bir konsol tutuyor, böylece konsol alt süreçleri (`git`, `wsl.exe`, `ssh`) artık görünür pencereler açmıyor.

## Önceki öne çıkanlar

- **Çapraz platform işletim sistemi sandbox'ı (v1.0.7):** `fcode-daemon sandbox-exec`, yerel shell komutlarını Linux Landlock `HardRequirement` (v1.0.7'te soket filtrelemesi olmadan dosya sistemi yalıtımı; sonraki sürümden itibaren ağ erişimi reddedildiğinde TCP bind/connect reddi de uygulanır, UDP ve diğer soket aileleri kapsanmaz), macOS Seatbelt SBPL ve Windows çalışma alanına özel AppContainer + kapanışta öldüren Job Object ile sınırlar. Kurulum hatası 126 ile çıkar ve komut sandbox dışında çalıştırılmaz.
- **Yerel kara kutu eval'ler (`crates/fcode-eval`, v1.0.7):** Python olmadan gerçek daemon ve CLI ikililerine karşı `multi_repo`, `policy_denied`, `active_turn_queue`, `edit_verify_undo` ve `swarm_dedup` senaryolarını çalıştırıp CTRF JSON çıktısı üretir.
- **Çok depolu, ilke ve kuyruk sertleştirmesi (v1.0.7):** yapılandırılmış `ToolPolicyDenied` sınıflandırması, etkin depo `cwd` yönlendirmesi, çok depolu `project_diagnostics`, HTTP 409 `SessionBusy` kuyruğu, atomik `/undo` kontrol noktası koruması (kardeş sembolik bağlantı takasları dahil) ve katı `llamacpp` loopback kontrolü.
- **Yükleyici ve TUI cilası (v1.0.7):** yalın `SHA256SUMS.txt` dosya adları ile geriye uyumlu Unix/Windows sağlama toplamı doğrulaması, temiz TUI karşılama yolu ve Signal Red paleti, matematiksel görsel anomali kapıları.
- **Vertical Pack v2 ve bildirimsel UI panelleri (v1.0.6):** isteğe bağlı `[vertical]`, slash komutu `[[modes]]` ve sınırlı schema_version=1 JSON'dan `sidebar`, `inspector`, `topbar_badge` ve `workbench_tab` yuvalarında host tarafından oluşturulan `[[ui_panels]]`. Kaçışlı host işleme, doğrulanmış vurgu renkleri ve oturum başına etkinleştirme.
- **Oturum Notları (v1.0.6):** SQLite `session_notes` (şema v5), CLI `fcode notes list|add|delete|export`, TUI `/note` ve `/notes`, Masaüstü Denetçi Notları ve Markdown transkript dışa aktarımı.
- **Ayrık daemon turları (v1.0.6):** istemler daemon'a ait görevlerde çalışır ve istemci bağlantıları kopsa bile sürer; `async: true`, tur durumu uç noktası ve journal/SSE yeniden oynatımı sonuçları kurtarır.
- **Kanonik çalışma alanı değişikliği kilitleri (v1.0.6):** dosya yazma, düzenleme, silme ve değişiklik yapan git komutlarını kanonik git worktree kökü başına sınırlı kuyruklamayla sıraya sokar; yapılandırılmış `workspace_lock_busy` hataları ve SIGKILL sırasında serbest bırakılan işletim sistemi danışma kilitleri.
- **MCP köprüsü oturum `cwd`'si (v1.0.6):** dikey MCP köprüleri kanonik oturum çalışma alanı `cwd` değerini devralır; panel kaynakları onay gerektiren oturumlarda güven gerektirir.
- **İmzalama durumu:** SignPath Foundation fcode'u onayladı; test imzalama CI'ı doğrulandı ve etkin, üretim Authenticode imzalaması HSM sürüm sertifikası verildiğinde devreye girer. O zamana kadar sürümler `SHA256SUMS.txt` ile doğrulanır.

## Yayımlanan dikeyler

- [ftooling/fsecurity](https://github.com/ftooling/fsecurity) v0.1.0 kaynak ve `SHA256SUMS.txt` içeren Linux önizleme sürüm çıktıları.
- [ftooling/fmath](https://github.com/ftooling/fmath) v0.1.0 kaynak ve `SHA256SUMS.txt` içeren Linux önizleme sürüm çıktıları.
- [ftooling/freverse](https://github.com/ftooling/freverse) v0.1.0 `SHA256SUMS.txt` içeren Linux x86_64 önizleme tarball'ı; diğer platformlar kaynaktan derlenir.
- [ftooling/vertical-template](https://github.com/ftooling/vertical-template) manifest v2 paketleri için v0.1.0 kaynak şablonu.

## Kurulum

v1.0.10 için yükleyiciler ve sağlama toplamları [GitHub releases sayfasında](https://github.com/ftooling/fcode/releases) yayımlanır. Kurulum betikleri `PATH`'inize dokunmadan önce bir sürümü indirir ve `SHA256SUMS.txt` dosyasını doğrular.

```powershell
# Windows PowerShell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

```bash
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

## İlk komutlar

```bash
fcode doctor                 # diagnose credentials, data dir, daemon, sibling binaries
fcode                        # interactive TUI (starts the daemon if needed)
fcode run "Read the architecture, run the relevant tests, and report evidence."
fcode swarm "Add a small health-check endpoint and verify it with the test suite."
fcode notes list             # per-session notes
```

## Bir bakışta kıyaslamalar

GitHub tarafından barındırılan CI çalıştırıcılarında (`ubuntu-latest` + `windows-latest`) aynı işteki tüm kurulabilir CLI rakiplerine karşı canlı ölçüldü (`benchmarks/results.json`, [çalıştırma 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809)):

| Araç | Ubuntu `--version` sıcak | Windows `--version` sıcak | Ubuntu tepe RSS | Soğuk `--version` (Ubuntu) | İkili dosya (Ubuntu / Windows) |
|---|---:|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 30.92 ms | 4.1 MiB | 1.33 ms | 26.6 MB / 19.8 MB |
| `opencode` | 105.09 ms | 174.26 ms | 89.1 MiB | 103.21 ms | 270.5 MB / 272.6 MB |
| `claude` | 11.66 ms | 47.24 ms | 40.8 MiB | 11.46 ms | 326.4 MB / 328.5 MB |
| `codex` | 42.10 ms | 110.67 ms | 49.7 MiB | 42.40 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1665.54 ms | 2424.75 ms | 213.6 MiB | 1661.34 ms | 0.0 MB / 0.0 MB |
| `aider` | 823.50 ms | 1202.65 ms | 75.8 MiB | 838.40 ms | 0.0 MB / 0.1 MB |

| fcode iç ölçümü | Ölçülen |
|---|---:|
| Daemon RSS, boşta (Ubuntu) | **15.1 MiB** |
| Daemon RSS, 10 oturum (Ubuntu) | **16.1 MiB** |
| Hash okuma (20k satır, Ubuntu) | **2.00 ms** |
| 200 atomik LINE#HASH düzenlemesi (Ubuntu) | **4.32 ms** |
| Hash düzenleme aktarım hızı (Ubuntu / Windows) | **46,269 / 30,276 düzenleme/s** |
| Süreç içi MCP DuplexStream dağıtım medyanı | **0.42 ms** (500 örnek) |
| SQLite WAL + sqlite-vec (v0.1.9) + FTS5 RRF (`k=60`) medyanı | **2.72 ms** (1,000 olay) |
| Hermes Harness-Bench | **7/7 (100.0%)**, **5.03 ms** içinde |

`N/A (not installed)` veya `N/A (install failed)` olarak işaretlenen hücreler, ilgili çalıştırıcıda resmi CLI paketinin ölçülmediğini gösterir. Tam yöntem, uyarılar ve mimari karşılaştırması: [Kıyaslamalar](./benchmarks.md).

## Açık standartlar

fcode, sahibi olmadığı protokolleri konuşur ve bunu açıkça söyler:

- **MCP** `2026-07-28` sunucusu, SHA-256 ile kilitlenmiş araç şemalarıyla stdio üzerinden; ayrıca stdio, Streamable HTTP ve SSE destekleyen oturum başına harici bir MCP istemcisi.
- **ACP** v1 ve v2; `fcode acp` arkasında gerçek bir motor yürütücüsüyle.
- Özel sağlayıcılar için **OpenAI uyumlu** chat completions, **Responses API**, **Anthropic Messages**, **Gemini generateContent** ve **Vertex AI** `generateContent` (saf Rust ADC/OAuth2) wire biçimleri.
- **OpenTelemetry** `gen_ai.chat` span'leri ve yalnızca eklemeli **SQLite** journal'ı (WAL, FTS5, sqlite-vec).

Paylaşılan iki adımlı sağlayıcı kurulumu CLI, TUI ve Masaüstü genelinde geçerlidir: algılanan bir yerel sunucu ya da 330 katalog sağlayıcısından birini seçin, ardından bir API anahtarıyla, tek tıkla yerel bağlantıyla veya Vertex AI ADC ile bağlanın. fcode'un sabitlediği tam sürümlerle birlikte tam liste [Açık Standartlar](./standards.md) sayfasındadır.

## Ad hakkında

Resmi ad `fcode`'tur; paket yöneticileri, URL'ler ve arama motorlarının gördüğü ad budur. En olmadık anda bir derleme başarısız olduğunda `f*ckcode` adını da yanıtlar. Eğlenceli sürümü görmek isterseniz sol üst köşedeki wordmark'ın üzerine gelin ya da olduğu gibi bırakın. İkili dosyalar ve kurulum komutları her iki durumda da sade `fcode` olarak kalır.
