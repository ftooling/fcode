---
description: "fcode'u kurun, yerel servisi başlatın, bir model sağlayıcısı bağlayın ve ilk doğrulanmış kodlama görevinizi terminal ya da masaüstü uygulamasından çalıştırın."
tagline: "fcode'u kurun ve ilk doğrulanmış kodlama görevinizi komut satırından çalıştırın."
---

# Başlangıç

fcode, Rust ile yazılmış yerel bir kodlama ajanı düzeneğidir. Journal'ın ve ajan döngüsünün sahibi tek bir daemon'dur; terminal, masaüstü uygulaması ve düzenleyici entegrasyonları bu daemon'un istemcileridir. Bu sayfa v1.2.0 sürümünü kapsar ve kurulumdan doğrulanmış bir değişikliğe
kadar yol gösterir.

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/architecture-dark-tr-phone.svg" width="360" height="562" />
    <img src="/diagrams/architecture-dark-tr.svg" alt="Tek daemon, beş kullanım yolu başlıklı fcode mimarisi diyagramı: CLI, TUI ve Masaüstü loopback HTTP ve SSE üzerinden fcode-daemon'a bağlanır; daemon fcode.sqlite3 SQLite WAL günlüğünün tek yazarıdır. MCP ve ACP stdio üzerinden ayrı süreçler olarak çalışır: MCP fcode-tools politika motorunu ve şema kilidini paylaşır, ACP kendi SessionEngine'i ve fcode-acp.sqlite3 günlüğüyle çalışır." width="1120" height="780" loading="eager" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/architecture-light-tr-phone.svg" width="360" height="562" />
    <img src="/diagrams/architecture-light-tr.svg" alt="Açık temada Tek daemon, beş kullanım yolu başlıklı fcode mimarisi diyagramı: CLI, TUI ve Masaüstü loopback HTTP ve SSE üzerinden fcode-daemon'a bağlanır; daemon fcode.sqlite3 SQLite WAL günlüğünün tek yazarıdır. MCP ve ACP stdio üzerinden ayrı süreçler olarak çalışır: MCP fcode-tools politika motorunu ve şema kilidini paylaşır, ACP kendi SessionEngine'i ve fcode-acp.sqlite3 günlüğüyle çalışır." width="1120" height="780" loading="eager" decoding="async" />
  </picture>
  <figcaption>CLI, TUI ve Masaüstü için tek daemon ve günlük; MCP ve ACP ayrı süreçler olarak çalışır.</figcaption>
</figure>

## Kurulum

**Önerilen:** tek satırlık kurulum betiği. Linux ve macOS'ta `install.sh` betiği `curl`, `tar`, `awk` ile `sha256sum` ya da `shasum` gerektirir ve kurmadan önce SHA-256 özetlerini denetler. Windows'ta `install.ps1` betiği yerleşik `Get-FileHash` ve `Expand-Archive` komutlarını kullanır ve ek araç gerektirmez.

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
npm install -g @ftooling/fcode
```

Linux x64/arm64 (glibc), macOS x64/arm64 ve Windows x64 üzerinde çalışır.

**Homebrew (macOS, Linux)**

```bash
brew install ftooling/tap/fcode
```

**Scoop (Windows)**

```powershell
scoop bucket add fcode https://github.com/ftooling/scoop-bucket
scoop install fcode
```

**Bir kez denemek için npx**

```bash
npx @ftooling/fcode
```

**Windows masaüstü uygulaması**

Yükleyiciyi [son sürümden](https://github.com/ftooling/fcode/releases/latest) indirin. Henüz imzalı değildir; indirmeyi aynı sürümdeki `SHA256SUMS.txt` ile doğrulayın.

**Kaynaktan**

Aşağıdaki [Kaynaktan kurulum](#kaynaktan-kurulum) bölümüne bakın.

</details>

## Kaynaktan kurulum

| Bileşen | Sürüm |
|---|---|
| Rust | 1.90+ (edition 2024) |
| Node | 22+ ve `pnpm` (yalnızca masaüstü webview) |
| Windows masaüstü | WebView2 çalışma zamanı |
| Linux masaüstü derlemesi | WebKitGTK 4.1 ve GTK 3 geliştirme paketleri |
| İsteğe bağlı araçlar | `cargo-nextest`, `cargo-deny`, `cargo-xwin`, `just`, `lefthook` |


```bash
git clone https://github.com/ftooling/fcode.git
cd fcode

cargo build --release -p fcode-cli -p fcode-tui -p fcode-mcp

pnpm --dir apps/desktop install
pnpm --dir apps/desktop build
pnpm --dir apps/desktop tauri build
```

İkili dosya çıktıları:

| İkili dosya | Amaç |
|---|---|
| `target/release/fcode` | birleşik CLI |
| `target/release/fcode-daemon` | journal + HTTP/IPC + swarm çalışma zamanı |
| `target/release/fcode-tui` | Ratatui istemcisi |
| `target/release/fcode-mcp` | stdio üzerinden MCP sunucusu |
| `apps/desktop/src-tauri/target/release/fcode-desktop` | masaüstü uygulaması |

Bunun yerine CLI'ı ve daemon'u `PATH`'inize kurmak için:

```bash
cargo install --path crates/fcode-daemon --locked
```

Bu, `fcode-cli` paketinin ikili dosyalarını kurar: hem `fcode` hem de `fcode-daemon`. `fcode`, kardeş ikili dosyalarını aynı dizinden başlatır; bu yüzden `fcode-tui` ve `fcode-mcp` dosyalarını onun yanında tutun (yukarıdaki sürüm derlemesi tam olarak bunu yapar).

::: tip Sürüm kanalı kurulumları
Önceden derlenmiş arşivler, Windows yükleyicisi ve `SHA256SUMS.txt` [son sürümde](https://github.com/ftooling/fcode/releases/latest) yayımlanır.

Ücretsiz kod imzalama [SignPath.io](https://signpath.io/) tarafından, sertifika ise [SignPath Foundation](https://signpath.org/) tarafından sağlanır.

SignPath Foundation fcode'u onayladı; test imzalama CI'ı etkindir ve üretim Authenticode imzalaması HSM sürüm sertifikası verildiğinde devreye girer. O zamana kadar sürümler imzasızdır ve `SHA256SUMS.txt` ile doğrulanır (bkz. [SECURITY.md](./security.md)).
:::

## Sıfır yapılandırmayla başlatma

İlk başlatma yapılandırma dosyası gerektirmez. fcode, kimlik bilgisi değişkeni ortamınızda zaten varsa bir ön ayarı kaydeder ve loopback portlarını yerel OpenAI uyumlu sunucular (`ollama`, `lmstudio`, `llamacpp`, `vllm`) için yoklar. Henüz hazır bir şey yoksa `/connect` kataloğundaki 330 sağlayıcıdan birini `fcode providers search <query>` ve `fcode providers connect <id>` komutlarıyla ekleyin.

Daemon asla bir rota uydurmaz. Hazır sağlayıcı yoksa istek sessiz bir yedeğe düşmek yerine görünür bir hatayla başarısız olur.

## Kimlik bilgileri

fcode sağlayıcı anahtarlarını ortamdan okur:

```bash
# presets use their own variables, for example:
OPENAI_API_KEY=...
ANTHROPIC_API_KEY=...
GEMINI_API_KEY=...
```

Bunları `~/.config/fcode/secrets.env` konumunda, `600` modunda, yerel ve commit edilmeyen bir dosyada tutun. Daemon, yapılandırılmış ortam değişkeni adlarını bu dosyadan ve süreç ortamından otomatik olarak çözer; kimlik bilgisi aramasında çalışma alanı dosyaları asla kullanılmaz.

Ön ayar sağlayıcıları kendi değişkenlerini kullanır (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY` ve benzerleri: bkz. [Sağlayıcılar ve Modeller](./providers.md)). Özel sağlayıcılar kendi değişken adlarını `providers.toml` içinde belirtir.

Anahtar eksik olsa bile daemon başlar. O sağlayıcıya yönelik istekler bunun ardından görünür bir `missing credential` hatasıyla reddedilir (fail-closed). Sessiz bir yedek yoktur.

## İki adımlı sağlayıcı kurulumu

CLI, TUI ve Masaüstü aynı iki adımlı akışı paylaşır: 1. adımda bir sağlayıcı seçin (üstte algılanan yerel sunucular, altta popüler ve aranabilir 330 sağlayıcılık katalog), ardından 2. adımda bir API anahtarı yapıştırın veya yerel sunucular için tek tıkla bağlantıyı ya da Vertex AI ADC'yi kullanın ve **Connect & Test** düğmesine basın.

CLI'dan:

```bash
fcode providers local                    # detected loopback servers
fcode providers search <query>           # search the 330-provider catalog
fcode providers connect <id> --key <KEY>
fcode providers connect google-vertex    # uses ADC, no API key
fcode providers                          # credential readiness for registered providers
```

Tam manuel kontroller Masaüstü'ndeki daraltılabilir **Advanced / Manual Edit** bölümünde ve CLI'da `fcode providers connect <id> --base-url <URL> --wire <wire> --models a,b --key-env ENV` komutuyla kullanılabilir kalır. Sağlayıcı daemon aracılığıyla `~/.config/fcode/providers.toml` dosyasına kaydedilir; anahtarlar satır içinde veya `~/.config/fcode/secrets.env` (mod `600`) içinde bulunabilir. Aynı katalog TUI'da `/connect` ile ve Masaüstü sağlayıcı sihirbazında (`/providers` veya **Connect Provider**) aranabilir.

## İlk çalıştırma

```bash
# Diagnose credentials, data dir, daemon, and sibling binaries
fcode doctor

# Headless one-turn agent with live tool cards
fcode run "Read the architecture, run the relevant tests, and report evidence."

# Interactive TUI (starts the daemon if needed)
fcode

# Start the TUI directly in a workspace
fcode ~/work/my-repo

# Native swarm in an isolated worktree
fcode swarm "Add a small health-check endpoint and verify it with the test suite."

# MCP server for editors
fcode mcp serve
```

`fcode` argümansız çalıştırıldığında TUI'ı geçerli dizinde açar. Daemon talep üzerine başlatılır ve logunu journal'ın yanına yazar.

## Neyin nerede yaşadığı

| Yol | İçerik |
|---|---|
| Veri dizini: Windows `%LOCALAPPDATA%\fcode`; diğer sistemlerde mutlak yolda `$XDG_DATA_HOME/fcode`, yoksa `~/.local/share/fcode` | journal (`fcode.sqlite3`), zamanlamalar, `mcp.json`, `daemon.log` |
| Yapılandırma dizini: Windows `%APPDATA%\fcode`; diğer sistemlerde `$XDG_CONFIG_HOME/fcode`, yoksa `~/.config/fcode` | `providers.toml`, beceriler, eklentiler, `workspaces.json` |
| `http://127.0.0.1:8899` | daemon HTTP + SSE API'si |

`FCODE_PROFILE` ya da `--profile` stabil olmayan bir profil seçtiğinde her iki
dizine de profil soneki eklenir (`fcode-dev`, `fcode-rc`); tek çözümleyici
`fcode-protocol` içindedir ve daemon, CLI, TUI, Masaüstü ve MCP sunucusu aynı
dizini döndürür. fcode verinizi taşımaz: önceki varsayılan dizin
`~/.local/share/fcode` journal içermeye devam ediyorsa ve yukarıdaki kural
başka bir dizini gösteriyorsa fcode eski dizini kullanmayı sürdürür. İki
dizin de journal içerdiğinde platform dizini kullanılır; hiçbir şey
birleştirilmez ya da silinmez, `fcode doctor` iki dizini de bildirir ve
diğerini nasıl açacağınızı anlatır: fcode'u ve daemon'unu sonlandırın,
`FCODE_DATA_DIR` değişkenini diğer dizine ayarlayın ve fcode'u yeniden
başlatın.

Ortam değişkeni geçersiz kılmaları:

| Değişken | Etkisi |
|---|---|
| `FCODE_DATA_DIR` | journal ve çalışma zamanı veri dizini |
| `FCODE_CONFIG_DIR` | yapılandırma dizini (`providers.toml`, beceriler, eklentiler) |
| `FCODE_DAEMON_URL` | TUI ve CLI istemcilerinin kullandığı daemon temel URL'si |
| `FCODE_MODEL` | varsayılan `provider/model` rotası |
| `FCODE_PROVIDERS_FILE` | `providers.toml` için alternatif yol |
| `FCODE_MAX_TOKENS` | isteğe bağlı çıktı token üst sınırı; ayarlanmamışsa model kataloğu çıktı sınırını kullanır ve bunu `512..=65536` aralığına sıkıştırır (katalogdan bağımsız yedek `8192`) |
| `FCODE_DISABLE_PRESETS` | ön ayar sağlayıcı kaydını atlamak için `1` olarak ayarlayın |
| `FCODE_SHELL_ALLOWLIST` | virgülle ayrılmış, izin listesine eklenecek ek shell programları |
| `FCODE_DENY_SHELL` | `0`/`false`/`no`/`off`/`allow` dışındaki herhangi bir değer shell'i devre dışı bırakır |
| `FCODE_OTEL_PROMPT_CAPTURE` | `gen_ai.chat` span'lerinde isteğe bağlı istem yakalama |

Güvenlikle ilgili değişkenler [Güvenlik Modeli](./security.md) sayfasında listelenmiştir.

## Kurulumu doğrulama

```bash
fcode providers   # provider and credential readiness
fcode models      # the explicit model lists and readiness dots
fcode doctor      # data dir, daemon, credentials, sibling binaries
```

Hazır durumu, bir canlı isteğin başarılı olduğunu değil, bir kimlik bilgisinin mevcut olduğunu belirtir. Yerel bir sunucuya karşı isteğe bağlı canlı kontrol için:

```bash
fcode run --model ollama/qwen2.5-coder:7b \
  "Read README.md and summarize the architecture in three bullets."
```

## Sonraki adımlar

- [CLI ve TUI](./cli-tui.md): her komut, bayrak ve tuş bağlaması.
- [Masaüstü Uygulaması](./desktop.md): Tauri v2 çalışma alanı.
- [Swarm Orkestrasyonu](./swarm.md): plan, eleştirmen, çalışanlar, çakışma veriyolu.
- [Sağlayıcılar ve Modeller](./providers.md): katalog, ön ayarlar ve özel rotalar.
- [Düzenek Köprüleri](./harness-bridges.md): diğer düzeneklere sınırlı yetki devri.
- [Uzantılar](./extensions.md): MCP, beceriler, eklentiler, bağlayıcılar.
