---
description: "fcode komut satırı aracını ve terminal arayüzünü öğrenin: komutlar, otomatik çalıştırmalar, klavye kısayolları, slash komutları ve kayıtlı demolar."
tagline: "Komutlar, kısayollar, slash komutları ve terminal demoları."
---

# CLI ve TUI

`fcode` tek bir ikili dosyadır: TUI'ı başlatır, headless turlar çalıştırır, swarm'ları orkestre eder ve daemon'u yönetir. TUI (`fcode-tui`), daemon ile HTTP ve SSE konuşan bir Ratatui istemcisidir: asla ikinci bir geçmiş tutmaz.

## Kayıtlı demolar

Bu sayfada belgelenen CLI yüzeylerinin üç kısa VHS terminal kaydı. GIF'ler dokümantasyon sitesiyle birlikte geldiği için tarayıcınızda kalır ve yerel bir `fcode` ikili dosyası tarafından asla getirilmez.

<figure class="shot">
  <img src="/demo/fcode-install-tui.gif" width="560" height="320" alt="fcode --version, fcode --help ve fcode attach --help komutlarını çalıştıran terminal kaydı." loading="eager" decoding="async" />
</figure>
<figure class="shot">
  <img src="/demo/fcode-attach.gif" width="560" height="320" alt="fcode daemon status, fcode session list ve fcode attach --help komutlarını çalıştıran terminal kaydı." loading="lazy" decoding="async" />
</figure>
<figure class="shot">
  <img src="/demo/fcode-swarm-mcp.gif" width="560" height="320" alt="fcode-mcp --version, fcode mcp --help, fcode plugin --help ve fcode swarm --help komutlarını çalıştıran terminal kaydı." loading="lazy" decoding="async" />
</figure>

## `fcode --help`

v1.2.0 üzerinde `fcode --help` çıktısı birebir:

```text
fcode: native coding-agent harness

USAGE:
    fcode                        Start the interactive TUI
    fcode <directory>            Start the TUI in a workspace
    fcode tui                    Explicit TUI entry point
    fcode attach <SESSION_ID>    Attach the TUI live to a running daemon session
    fcode run <prompt>           Run one real agent turn
    fcode swarm <goal>           Orchestrate a plan/critic/worker swarm
    fcode daemon [OPTIONS]       Start the daemon
    fcode acp [--protocol 1|2] [--setup]
                                 Start the ACP server or provider setup
    fcode mcp <COMMAND>          Manage MCP servers, native presets and bridges
    fcode models                 Show the strict model allowlist
    fcode providers [COMMAND]    list, search, connect, local, keys, test, add, delete, reload, sync
    fcode sessions               List sessions
    fcode remote <COMMAND>       pair, devices, revoke paired remote devices
    fcode notes <COMMAND>        list, add, delete, export per-session notes
    fcode memory <COMMAND>       remember, search, list, inspect, prune
    fcode automations <COMMAND>  list, plan, add, run, toggle, enable, disable, remove
    fcode schedule <COMMAND>     Alias for automations
    fcode skills <COMMAND>       Discover or install pinned skills
    fcode plugins <COMMAND>      list, create, inspect, install, enable, disable, reload, run
    fcode packs <COMMAND>        Search, inspect, install, update, remove signed vertical packs
    fcode commands <COMMAND>     list and run plugin slash commands
    fcode usage [--json|--otlp]  Show local telemetry & usage summary or export OTLP
    fcode statusline [OPTIONS]   Render compact Clawd-grade companion statusline
    fcode connectors <COMMAND>   Show one-click connector templates
    fcode workspaces <COMMAND>   Recent, pinned, and remembered workspaces
    fcode tree                   List fcode git worktrees
    fcode worktree <COMMAND>     create, list, inspect, diff, patch, apply, remove
    fcode bench [--json]         Run reproducible local micro-benchmarks
    fcode doctor [--redact] [--fix] Diagnose or repair credentials, daemon, data dir
    fcode bug-report [--json]    Generate a PII-scrubbed GitHub issue draft
    fcode update [--check|--yes] Check and verify GitHub Releases updates
    fcode help [COMMAND]         Print this help, or the help of a command
    --profile <NAME>             Runtime profile: dev (8900), rc (8898), stable (8899)
    --version, -h, --help

RUN OPTIONS:
    --cwd <PATH>       Workspace (default: current directory)
    --model <ROUTE>    Provider/model (default: FCODE_MODEL or first ready model)
    --max-steps <N>    Agent step budget per turn (4..512, default 64)
    --runtime-mode <mode>  approval-required, auto-accept-edits, auto, or full-access
    --worktree [name]  Isolate this session in a git worktree
    --json             Machine-readable final object
    --output-format <fmt>  text, json, or stream-json (NDJSON events)

SWARM OPTIONS:
    --cwd <PATH>         Workspace (default: current directory)
    --plan-model <ROUTE>  --critic-model <ROUTE>  --worker-model <ROUTE>
    --parallel <1-4>      --no-worktrees
    --json

WORKTREE OPTIONS:
    --cwd <PATH>          Workspace (default: current directory)
    --base <REV>          Base revision for create (default: HEAD, e.g. HEAD~1 or HEAD^)
    --output, -o <PATH>   Write exact patch bytes to a file (patch)
    --digest <SHA256>     Require the reviewed patch digest before applying (apply, required with --yes)
    --yes, --approve      Confirm applying the reviewed patch named by --digest (apply)
    --force               Remove a dirty, unreadable or unreachable-detached worktree or unmerged branch (remove)
    --json                Machine-readable JSON output
```

Varsayılan rota `FCODE_MODEL` değişkeninden gelir, yoksa ilk hazır sağlayıcıya düşer. `fcode --version` sürümü ve derlemeye gömülü kısa git commit SHA'sını yazar (`fcode 1.2.0 (commit abc1234)`).

## Headless çalıştırmalar

```bash
# one real agent turn, live tool cards on stdout
fcode run --cwd ~/repo "Fix the failing test"

# machine-readable outcome: sessionId, outcome, reasoning, usage
fcode run --json "Summarize the architecture in three bullets."

# NDJSON stream: one event per line plus a final outcome object
fcode run --output-format stream-json "Summarize the architecture in three bullets."

# step budget override: the turn pauses cleanly with a summary at the limit
fcode run --max-steps 32 "Audit the workspace and report findings"

# headless runtime mode (default auto-accept-edits; auto/full-access allow shell)
fcode run --runtime-mode auto "Fix the failing test and run it"

# approval-required needs an interactive approval surface and is rejected by
# fcode run; use it with ACP or the daemon HTTP API instead.
```

`fcode run` çıkış kodları orkestratörler için kararlıdır: `0` tamamlandı, `3` adım bütçesinde duraklatıldı, `4` sağlayıcı/arka uç hatası, `130` iptal edildi, `2` bozuk daemon yanıtı (oturum kimliği eksik), diğer yerel hatalar için `1`.

`fcode run` bir oturum oluşturur, bir istem gönderir, journal olaylarını geldikçe akıtır ve son asistan akıl yürütmesini ve token kullanımını yazdırır. Hata, sıfır olmayan bir çıkış koduyla ve daemon'un arındırılmış hatasıyla sonlanır.

## CLI'dan swarm

```bash
fcode swarm --cwd ~/repo \
  --plan-model openai/gpt-5.2 \
  --critic-model anthropic/claude-sonnet-4-5 \
  --worker-model ollama/qwen2.5-coder:7b \
  --parallel 2 \
  "Add a health-check endpoint and verify it"
```

- `--parallel` değeri `1..=4` aralığına sıkıştırılır (varsayılan `2`).
- `--no-worktrees` çalışanları paylaşılan çalışma alanında çalıştırır; bu, yürütme sonrası bir çakışma paylaşılan bir yazmayı geri alamayacağı için sıralı çalışmayı zorunlu kılar.
- `--json` insan özeti yerine swarm olay akışını üretir.

Plan ve eleştirmen sözleşmeleri için bkz. [Swarm Orkestrasyonu](./swarm.md).

## Tanılama ve envanter

```bash
fcode doctor        # data dir, daemon, credentials, sibling binaries
fcode providers     # built-in and custom providers with readiness
fcode models        # allowlist revision, ready providers, routes and capability
fcode sessions      # id, status, model, title
fcode tree          # fcode git worktrees in this repository
fcode bench         # local micro-benchmarks (see Benchmarks)
fcode upgrade       # version, channel, install locations
```

`fcode doctor`, yalnızca veri dizini yazılabilirse, daemon yanıt verirse ve en az bir kimlik bilgisi mevcutsa `doctor: OK` yazdırır. Eksik kardeş ikili dosyalar bildirilir ancak çalıştırmayı başarısız yapmaz.

## TUI

`fcode`, `fcode tui` veya `fcode <directory>` ile başlatın. Başlatıcı `fcode-daemon` sürecini talep üzerine başlatır, TUI'ı `FCODE_DAEMON_URL` ile ona yönlendirir ve `--cwd` bayrağını iletir.

### Tuşlar

| Tuş | Eylem |
|---|---|
| <kbd>Enter</kbd> | istemi gönderir veya seçili palet/slash girdisini çalıştırır |
| <kbd>Esc</kbd> | bir overlay'i kapatır, girdiyi temizler veya bekleyen onayı reddeder |
| <kbd>Tab</kbd> | swarm hiyerarşi panelini açar/kapatır |
| <kbd>↑</kbd> / <kbd>↓</kbd> | transkriptte kaydırır (takip modunu kapatır) |
| <kbd>PageUp</kbd> / <kbd>PageDown</kbd> | bir sayfa kaydırır (12 satır) |
| <kbd>End</kbd> | takip moduna döner |
| <kbd>Backspace</kbd> | son girdi karakterini siler |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> / <kbd>Ctrl</kbd>+<kbd>K</kbd> / <kbd>Ctrl</kbd>+<kbd>/</kbd> | aranabilir komut paletini açar |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> | yeni taslak başlatır; oturum ilk mesajda oluşturulur |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | swarm yan panelini açar/kapatır |
| <kbd>Ctrl</kbd>+<kbd>L</kbd> | yerel transkripti yeniden çizer ve temizler (journal korunur) |
| <kbd>Ctrl</kbd>+<kbd>O</kbd> | satır içi diff incelemesini açar/kapatır |
| <kbd>Ctrl</kbd>+<kbd>T</kbd> | oturum ağacını açar |
| <kbd>Ctrl</kbd>+<kbd>A</kbd> / <kbd>Ctrl</kbd>+<kbd>E</kbd> | satır başına / sonuna atlar |
| <kbd>Ctrl</kbd>+<kbd>W</kbd> / <kbd>Ctrl</kbd>+<kbd>U</kbd> | önceki kelimeyi siler / satırı temizler |
| <kbd>Ctrl</kbd>+<kbd>G</kbd> | tam ekran ve satır içi görünüm arasında geçiş yapar |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | tek tek akıl yürütme blokları arasında döner |
| <kbd>Shift</kbd>+<kbd>Tab</kbd> | izin modu arasında döner |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> / <kbd>Ctrl</kbd>+<kbd>Q</kbd> | çıkar |

Satır içi ve tam ekran görünümler DECSET 2026 senkronize çıktısı yayar; böylece terminal güncelleme ortasında yırtılmak yerine tüm kareleri boyar.

### Slash komutları

Tamamlama menüsünü açmak için <kbd>/</kbd> yazın; <kbd>↑</kbd>/<kbd>↓</kbd> seçer ve <kbd>Enter</kbd> çalıştırır. Kayıt defteri, <kbd>Ctrl</kbd>+<kbd>P</kbd>'nin listelediği kayıt defteriyle aynıdır.

| Komut | Eylem |
|---|---|
| `/help` | aranabilir tuş ve komut yardımı |
| `/new` | yeni taslak; oturum ilk mesajda oluşturulur |
| `/continue` | adım bütçesinde duraklatılmış bir turu sürdürür |
| `/sessions`, `/tree` | oturum ağacı ve dallar |
| `/compact`, `/clear` | yerel transkripti sıkıştırır veya temizler |
| `/model <route>` | sağlayıcı/model değiştirir (argümansız seçiciyi açar) |
| `/models` | aranabilir model seçiciyi açar |
| `/goal <goal>` | doğrulama geçene kadar otonom uygulama döngüsü |
| `/fix [failure]` | en son hatayı tanılar ve düzeltir |
| `/provider` | sağlayıcı hazır durumu ve sıkı izin listesi |
| `/connect` | 330 sağlayıcının aranabilir kataloğu; `<id> --key <key>` veya manuel `--base-url`, `--wire`, `--models` bayraklarıyla yerinde bağlanın (`/disconnect` birini kaldırır) |
| `/effort` | low, medium, high, max, ultra arasında döner |
| `/permissions` | Ask → Plan → Auto-Edit → Swarm-Auto arasında döner |
| `/cd [path]` | çalışma alanı seçici veya doğrudan yol |
| `/worktree` | yönetilen git worktree'lerini gösterir |
| `/branch` | konuşmayı bir alt oturuma kopyalar |
| `/diff` | satır içi diff incelemesini açar/kapatır |
| `/review` | geçerli diff üzerinde gözden geçirici turu |
| `/undo` | en yeni kontrol noktalı düzenlemeyi geri yükler |
| `/swarm <goal>` | gerçek orkestratör → planlayıcı → eleştirmen → çalışan çalıştırması |
| `/agents` | swarm çekmecesini ve ajanlar arası mesajları açar |
| `/research <topic>` | raporla salt okunur depo araştırması |
| `/memory remember\|search\|list\|prune` | CoALA belleği ve journal araması |
| `/mcp`, `/mcp config` | canlı oturum MCP sunucuları ve araçları, yerel ön ayarlar ve yapılandırılmış MCP sunucuları; ham MCP yapılandırmasını yazdırır |
| `/plugins`, `/skills` | uzantı merkezleri (ayrı eklenti listesi ve beceri kaynakları) |
| `/rename <title>` | etkin oturumu yeniden adlandırır |
| `/schedule` | zamanlanmış, güvenli tarafta kalıp reddeden işler (fail-closed) |
| `/theme` | tema isteği (terminal paleti belirleyici kalır) |
| `/mascot` | resmi maskot animasyon modunu açar/kapatır |
| `/cost` | token kullanımı ve geçen süre |
| `/status` | daemon/oturum/çalışma alanı durumu |
| `/doctor` | yerel tanılama özeti |
| `/export` | transkripti markdown olarak yazar |
| `/quit` | çıkar |

Bilinmeyen yerleşik komutlar `/api/v1/commands` tarafından bildirilen eklenti slash komutlarına düşer; hatalar durum satırına ``unknown command `/foo` `` olarak yazılır.

### Overlay'ler

- **Palet** (<kbd>Ctrl</kbd>+<kbd>P</kbd>): her slash komutunun filtrelenebilir listesi.
- **Model seçici**: yalnızca sağlayıcısı hazır olan rotalar seçilebilir.
- **Oturum ağacı**: oturum başlıkları, üst bağlantılar, dal değiştirme, dal oluşturma.
- **Çalışma alanı seçici**: dizin tarayıcısı; <kbd>Backspace</kbd> üst dizine gider.
- **Bellek**: CoALA öğeleri ve journal arama sonuçları.
- **MCP**: kapsam ve etkin durumuyla yapılandırılmış sunucular.
- **Beceriler**: etkin durumlarıyla yerleşik, genel ve çalışma alanı `SKILL.md` kaynakları.
- **Yardım**: yukarıdaki tuş ve komut başvurusu.

### Durum satırı

Durum satırı istemcinin canlı durumunu bildirir: bağlantı, palet ipuçları, bir turun çalışıp çalışmadığı, çalışma alanı onayı ve daemon tarafından iletilen hatalar. Bir istemin neden reddedildiğini görmenin en hızlı yolu budur: örneğin çalışma alanı onaylanmadan önce verilen bir `/swarm`.

## Düzenleyici entegrasyonu

```bash
fcode acp --protocol 1   # Agent Client Protocol, real engine executor
fcode acp --protocol 2
```

Bir ACP istemcisini `command: fcode`, `args: ["acp", "--protocol", "1"]` olarak ayarlayın. Aktarım seçenekleri için bkz. [Açık Standartlar](./standards.md).

## Dil değiştirme

TUI ve masaüstü İngilizce veya Türkçe çalışır. `/language` seçimi değiştirir ve bu seçim oturumlar arasında kalıcı olur; masaüstü kabuğu ve ana TUI yüzeyleri bunu izler, ancak az sayıda düşük seviyeli daemon tanılaması İngilizce kalır.

## Otomasyonlar

`/automations` otomasyon planlayıcısını açar: mevcut rutinleri listeleyin, doğal dildeki bir hedeften yeni bir rutin planlayın, zamanlanmış veya tek seferlik bir iş ekleyin, bir rutini çalıştırın, açıp kapatın ya da kaldırın. Rutinler yerel SQLite deposunda kalıcıdır. Planlayıcı izin listesinden model seçer ve efor seviyelerini (low, medium, high, max, ultra) izler.

## Kullanım izleme

`/usage`, yerel SQLite telemetri deposundan oturum başına token tüketimini ve geçen süreyi gösterir. OTLP dışa aktarımı isteğe bağlıdır ve varsayılan olarak kapalıdır (`FCODE_OTEL_PROMPT_CAPTURE`).

TUI oturum komutları `/new`, `/rename <title>`, `/delete confirm`, `/copy`, `/open` ve `/brand` (wordmark açığa çıkarma) içerir. `@` yazmak git tarafından izlenen dosyalar üzerinde bulanık bir seçici açar; Tab veya Enter `@path` ekler ve gönderim, başvurulan dosya içeriğini sınırlı bağlam olarak ekler.
