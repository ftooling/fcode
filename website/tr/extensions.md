---
description: "Beceriler, eklentiler, tek tıkla bağlayıcılar ve yerel ya da uzak MCP sunucularıyla fcode'a yetenek ekleyin; güvenli tutan kuralları görün."
tagline: "Beceriler, eklentiler, bağlayıcılar ve MCP sunucularıyla yetenek ekleyin."
---

# Uzantılar: MCP, Eklentiler, Beceriler

Durum: v1.1.0. fcode'un uzantı yüzeyleri küçük ve bildirimseldir: beceriler markdown'dır, eklentiler bir TOML manifesti artı bir komut listesidir, bağlayıcılar MCP kayıt defterine tek tıkla eklenen şablonlardır. Her uzak kurulum 40 karakterlik tam bir commit SHA'sına sabitlenir, böylece değişebilir bir üst kaynak sonraki başlatmada çalışan şeyi değiştiremez.

Aşağıdaki CLI komutları masaüstü **Settings** merkezinde ve **Plugins & Skills** sayfasında da karşılık bulur; bu sayfa Eklentiler ve Beceriler'i ayrı sekmelerde tutar. Ham yapılandırma dosyaları ve beceri/eklenti klasörleri masaüstü sayfasından tek tıkla açılır (ve `/mcp config` TUI'da ham MCP yapılandırmasını yazdırır).

## Beceriler

Bir beceri, `SKILL.md` dosyası içeren bir dizindir. fcode bunları öncelik sırasına göre keşfeder:

| Kapsam | Kök |
|---|---|
| yerleşik | daemon ikili dosyasına dahil edilir (`/swarm`) |
| çalışma alanı | `<workspace>/.fcode/skills/<name>/SKILL.md` |
| çalışma alanı (eski) | `<workspace>/.agents/skills/<name>/SKILL.md` |
| genel | `~/.config/fcode/skills/<name>/SKILL.md` |

Listelerde gösterilen açıklama front matter `description:` alanından gelir; yoksa ilk 40 satır içindeki ilk `# ` başlığına düşer. Bir çalışma alanı veya genel beceri yerleşik `swarm` girdisini asla gölgeleyemez. Açma/kapama anahtarları `plugins.json` içinde kalıcıdır (yerleşik komut için `plugins.swarm` ve dosya becerileri için `skills.<name>`). Masaüstü Beceriler sekmesi yeni bir çalışma alanı veya genel beceri ekleyebilir ve iki beceri klasöründen birini doğrudan açabilir; TUI aynı listeyi `/skills` ile sunar.

Ajan sistem istemi, etkin becerilerin kısa bir kataloğunu içerir: her girdi adı, kapsamı ve temizlenmiş, uzunluğu sınırlı bir açıklamayı gösterir. Devre dışı beceriler bu kataloğa girmez. Katalog 64 beceride veya 6 KiB bayt bütçesinde, hangisi önce gelirse, durur; bu sınırdan sonraki etkin beceriler isteme eklenmez. Model, bir görev listedeki bir beceriyle eşleştiğinde `skill` aracını `name` bağımsız değişkeniyle çağırır: dosya tabanlı bir beceri için sınırlı `SKILL.md` içeriğini yükler; yerleşik `swarm` becerisi ise `SKILL.md` yüklemeden `/swarm <goal>` komut rehberini döndürür. Yükleyici bilinmeyen veya devre dışı adları, sembolik bağlantılı beceri köklerini, beceri dizinlerini veya `SKILL.md` dosyalarını ve kanonikleştirilmiş çalışma alanının dışına çıkan çalışma alanı beceri köklerini ya da yollarını reddeder; `.fcode` dizininin çalışma alanı içindeki başka bir dizine sembolik bağlantı olması gibi her sembolik bağlantılı yol bileşenini reddetmez. Bozuk, aşırı büyük veya geçersiz UTF-8 dosyaları oturumu sonlandırmadan normal araç hatası olarak bildirir. Çalışma alanı ilkesi katı-red (hard-deny) kuralları keşfe, istem kataloğuna ve `skill` yüklemelerine uygulanır: standart çalışma alanı ve genel beceri kökleri yalnızca yerleşik `.fcode` ve `~/.config/fcode` dizin reddetme desenlerinden muaftır, depo tarafından yapılandırılan katı-red kuralları ise onları yine engeller. Beceri metni güvenilmeyen rehber olarak çerçevelenir: bir iş akışı önerebilir ancak izinleri, kum havuzunu, araç izin listelerini, onay politikasını veya güven sınırlarını asla değiştiremez.

```bash
fcode skills list                # discovered skills with scope and path
fcode skills list --json
fcode skills paths               # the roots being scanned
```

Daemon aynı keşfi ve yönetimi `GET /api/v1/skills`, `POST /api/v1/skills` ve `POST /api/v1/skills/{name}/toggle` üzerinden de sunar.

```bash
# install a pinned skill into the user scope
fcode skills install https://github.com/example/journal-summary-skill \
  --pin 0123456789abcdef0123456789abcdef01234567

# install into the current workspace instead
fcode skills install https://github.com/example/journal-summary-skill \
  --pin 0123456789abcdef0123456789abcdef01234567 --workspace
```

Kurallar:

- kaynak, boşluk ve `..` içermeyen bir `https://` Git URL'si olmalıdır;
- `--pin` tam olarak 40 onaltılık karakter olmalıdır: dal ve etiket adları reddedilir;
- depo kökünde `SKILL.md` içermelidir, aksi halde kurulum geri alınır;
- checkout sonrasında `.git` meta verileri kaldırılır, böylece güncelleme yeni bir sabitlenmiş kurulumdur.

Yüklü beceri yokken `list` yerleşik `swarm` girdisini ve `no skills found · add .fcode/skills/<name>/SKILL.md` ipucunu gösterir.

## Eklentiler: Cordis esinli DI çalışma zamanı

Bir eklenti, `fcode-plugin.toml` manifesti içeren bir dizindir:

```toml
name = "journal-summary"
version = "1.0.6"
description = "Draft a journal summary from the journal"
capabilities = ["process", "files"]

[[middlewares]]
name = "log"
description = "Log every command execution"

[[commands]]
name = "notes"
description = "Run the journal-summary generator"
executable = "generate-notes"    # bare program name, no path separators
args = ["--from-journal"]
```

### Eklenti manifesti sıkı doğrulama

- `name` `[a-z0-9_-]` ile eşleşmeli ve 1..=48 bayt arasında olmalıdır
- `capabilities` şunlardan biri olmalıdır: `process`, `files`, `network`,
  `tools.register`, `commands.register`, `middleware.tool`, `ui.settings`,
  `ui.panels`, `vertical.mode`, `automation.trigger`, `mcp.bridge`
- her katkıda bulunulan uzantı yeteneğini bildirmelidir: `[[commands]]` için
  yalnızca `commands.register` manifest doğrulamasından geçer, ama komut
  çalıştırmak `process` ister ve `process` olmadan yetenek reddi döner;
  yalnızca `process` çalıştırmayı destekler. Araçlar, middleware,
  tetikleyiciler, köprüler, modlar, paneller ve ayar arayüzü sırasıyla
  `tools.register`, `middleware.tool`, `automation.trigger`, `mcp.bridge`,
  `vertical.mode`, `ui.panels` ve `ui.settings` gerektirir
- komut adları `[a-zA-Z0-9_-]` ile eşleşmelidir
- çalıştırılabilirler çıplak program adları olmalıdır: yol ayırıcı veya `..` reddedilir
- manifest 256 KiB ile sınırlıdır
- `version` semver biçimindedir

### Kapsam

| Kapsam | Kök |
|---|---|
| çalışma alanı | `<workspace>/.fcode/plugins/<name>/fcode-plugin.toml` |
| kullanıcı | `~/.config/fcode/plugins/<name>/fcode-plugin.toml` |

Kullanıcı eklentilerinin etkinleştirme ve devre dışı bırakma durumu `~/.config/fcode/plugins-enabled.json` içinde yaşar. `fcode plugins enable|disable` ve daemon'ın etkinleştirme/devre dışı bırakma API'si bu dosyaya yazar, daemon başlarken bu dosyayı okur. Yerleşik eklenti anahtarları `~/.config/fcode/plugins.json` içinde tutulur; eksik girdi etkin sayılır. `fcode plugins list`, `enable` ve `disable` ile aynı daemon adresinde çalışan bir daemon varsa etkin durumu ondan okur, yoksa dosyaları okur. Keşfedilen ama etkin olmayan bir kullanıcı eklentisi `off` olarak listelenir ve `fcode plugins enable <name>` ile etkinleştirilene kadar çalışmaz. `plugins-enabled.json` içindeki bir ad yalnızca aynı adlı **kullanıcı** eklentisini etkinleştirir. `<workspace>/.fcode/plugins/` altındaki çalışma alanı eklentileri listelenir ama henüz başlatılmaz: `fcode plugins list` ve `GET /api/v1/extensions` bunları `off` olarak ve `workspace plugins are not started yet; install it for the user` nedeniyle gösterir; etkinleştirme aynı nedenle reddedilir ve durum dosyasına hiçbir şey yazılmaz, `fcode plugins install --workspace` de aynı nedeni yazdırır. Bir çalışma alanı eklentisi aynı adlı kullanıcı eklentisinin yerini almaz. Boş durum ipucu `no plugins installed · .fcode/plugins/<name>/fcode-plugin.toml` şeklindedir. Masaüstü Eklentiler sekmesi her eklentiyi sürümü, kapsamı, etkin durumu ve bildirilen izinleri (`process`, `files`, `network`) ile listeler ve yerleşik becerileri listeye karıştırmadan ham yapılandırma ile genel/çalışma alanı klasörü eylemlerini sunar.

### CLI komutları

```bash
fcode plugins list                # name, scope, enabled flag, version, description
fcode plugins list --json
fcode plugins inspect journal-summary
fcode plugins enable journal-summary
fcode plugins disable journal-summary

fcode plugins install https://github.com/example/fcode-plugin \
  --pin 0123456789abcdef0123456789abcdef01234567 [--workspace]

fcode plugins reload journal-summary
fcode plugins create journal-summary  # scaffold a new plugin manifest
```

### `examples/plugins/` içinde 3 örnek

1. **journal-summary**: journal'dan bir özet üretir
2. **health-check**: `just ci` çalıştırır ve süreç/çıkış kodunu raporlar
3. **stats**: depo istatistiklerini özetler (commit'ler, katkıda bulunanlar vb.)

Her örnek bir `fcode-plugin.toml`, en az bir komut ve kesişen kaygılar için `[[middlewares]]` gösterimi içerir.

## Bağlayıcılar

Bağlayıcılar, daemon kayıt defterine doğrulanmış bir MCP sunucu girdisi yazan şablonlardır. Kimlik bilgileri çalışma zamanında ortamdan okunur; hiçbir sır `mcp.json` içine asla yazılmaz.

```bash
fcode connectors list            # name, description, command, credential env
fcode connectors list --json
fcode connectors add github --scope global
fcode connectors add tavily --scope project --project ~/repo

# the same registry, from the MCP command group
fcode mcp add-connector github --scope global
```

| Bağlayıcı | Komut | Kimlik bilgisi |
|---|---|---|
| `github` | `npx -y @modelcontextprotocol/server-github` | `GITHUB_PERSONAL_ACCESS_TOKEN` |
| `exa` | `npx -y exa-mcp-server` | `EXA_API_KEY` |
| `tavily` | `npx -y tavily-mcp` | `TAVILY_API_KEY` |
| `firecrawl` | `npx -y firecrawl-mcp` | `FIRECRAWL_API_KEY` |
| `context7` | `npx -y @upstash/context7-mcp` | `CONTEXT7_API_KEY` |
| `playwright` | `npx -y @playwright/mcp@latest` | yok |
| `sqlite` | `npx -y @modelcontextprotocol/server-sqlite` | yok |
| `postgres` | `npx -y @modelcontextprotocol/server-postgres` | `DATABASE_URL` |
| `sentry` | `npx -y @sentry/mcp-server` | `SENTRY_AUTH_TOKEN` |
| `linear` | `npx -y linear-mcp` | `LINEAR_API_KEY` |

`scope` `global` veya `project` olmalıdır; proje kapsamı `--project` gerektirir. Zaten mevcut olan bir bağlayıcıyı eklemek girdisini değiştirir.

## MCP sunucusu

```bash
fcode mcp serve                 # stdio server (spawns fcode-mcp)
fcode mcp list
fcode mcp add local-tools --command /usr/local/bin/my-mcp --scope global
fcode mcp add project-tools --command ./bin/mcp --scope project --project ~/repo
fcode mcp toggle local-tools
fcode mcp inspect local-tools
fcode mcp remove local-tools
```

Yapılandırma: veri dizinindeki `mcp.json` (`$XDG_DATA_HOME/fcode`, yoksa `~/.local/share/fcode`; Windows'ta `%LOCALAPPDATA%\fcode`).

```json
{
  "servers": [
    {
      "name": "project-tools",
      "command": "./bin/mcp",
      "scope": "project",
      "project": "/home/user/repo",
      "enabled": true
    }
  ]
}
```

### Masaüstü MCP akışı

Masaüstü MCP sayfası ekleme akışını iki net sekmede tutar: **Local (stdio)** ad, komut ve argümanlar isterken **Remote (HTTP/SSE)** ad, URL ve isteğe bağlı Bearer/OAuth kimlik bilgileri ister. Ortam değişkenleri, özel başlıklar, kapsam ve proje yolu bir **Advanced** katlanır bölümü altında yer alır. Liste `Ready` / `Offline` / devre dışı durumunu, aktarım ve kimlik doğrulama rozetlerini ve açma/kapatma ile kaldırma eylemlerini gösterir. **Open Raw Config** şema doğrulamalı bir uygulama içi düzenleyici ile bir **Open in system editor** eylemini açar; **Open config folder** canlı `mcp.json` konumunu gösterir.

### Uzak MCP sunucuları

`fcode mcp add` uzak bir uç noktayı da kabul eder:

```bash
fcode mcp add remote-tools --url https://mcp.example.com/rpc --scope global
```

Uzak sunucular, web araçlarıyla aynı ağ korumaları arkasında Streamable HTTP/SSE üzerinden çalışır: yalnızca HTTPS, aynı kaynak doğrulaması ve özel veya IMDS adresleri ilk bağlantıdan önce reddedilir. Kaybolan bir uzak sunucu sessiz bir atlama değil, görünür bir araç hatasıdır.

### Ham yapılandırmayı aç

Her kayıt defteri düzenlemesinin ham bir kaçış kapısı vardır. Masaüstü MCP ve sağlayıcı panelleri arkalarındaki tam `mcp.json`, `plugins.json` veya `providers.toml` dosyasını doğrulanmış bir düzenleyicide veya sistem varsayılan düzenleyicisinde açar ve yapılandırma klasörünü gösterir; TUI `/mcp config` ile ham MCP yapılandırmasını yazdırır. `fcode mcp inspect` saklanan bir girdiyi saklandığı gibi yazdırır ve CLI panellerin okuduğu aynı dosyaları yazar. Kayıtlar yazma anında doğrulanır; doğrulamadan geçmeyen dosya reddedilir ve son bilinen iyi kayıt defteri etkin kalır.

Sunucunun kendisi (`crates/fcode-mcp`), daemon ile aynı politika motoruyla desteklenen, stdio üzerinden gerçek bir MCP `2026-07-28` sunucusudur:

| Araç | Amaç |
|---|---|
| `read` | `LINE#HASH` çapalarıyla bir dosyayı okur |
| `edit` | atomik çapalı değiştirme/silme/ekleme |
| `search` | gitignore farkındalıklı yol ve içerik araması |
| `policy` | çalışma alanı sınırlarını raporlar |
| `tool_search` | oturum yerelinde ertelenmiş araç keşfi |
| `worktree_create` / `worktree_list` / `worktree_remove` | yönetilen worktree'ler |

- Araç şemaları `schema-lock.json` içinde SHA-256 ile kilitlenir ve derleme ile test zamanında doğrulanır; ertelenmiş araçlar genel olarak değil MCP oturumu başına açılır.
- Her yol kanonikleştirilir ve çalışma alanı köküyle sınırlanır; salt okunur modda yazmalar devre dışıdır.
- OAuth kaynak meta verileri HTTPS ve aynı kaynak olmalıdır; özel/IMDS adresleri reddedilir.
- Stdio sunucusu stdout'a asla protokol gürültüsü yazmaz.

### Yerel ön ayarlar

`fcode mcp presets`, altı kimlik bilgisi gerektirmeyen, çalışma alanı kapsamlı sunucuyu listeler: `fcode-filesystem`, `fcode-git`, `fcode-memory`, `fcode-web`, `fcode-diagnostics` ve `fcode-docs`. Stdio ve süreç içi `DuplexStream` üzerinden çalışırlar ve SHA-256 şema kilidi kapsamındadır. Birini `fcode mcp install fcode-git` ile kurun.

::: warning v1.0.6 ne sunar
MCP **sunucusu** (stdio) ve **harici MCP istemcisi** (stdio, Streamable HTTP ve SSE; oturum başına `mcp_servers`, statik `mcp.json`, headless güven politikası, `mcp__<server>__<tool>` ad alanı, sunucu başına zaman aşımları ve kapatma ile), yerel ön ayarlar, şema kilidi, SSRF koruması, çalışan `pre_tool` ve `post_tool` ara katman kancalarına sahip Cordis esinli eklenti DI çalışma zamanı, CLI/TUI/Masaüstü genelinde paketlenmiş slash komut kaydı (`/api/v1/commands`), sürüm/SHA-256 kurulum pin doğrulaması ve Masaüstü ile TUI'da ayrı Eklentiler/Beceriler yönetimi. Hiçbir `fmath` veya `fsecurity` kodu pakete dahil edilmez.
:::

## Çalışma alanları

```bash
fcode workspaces list            # numbered recents with pin markers
fcode workspaces list --json
fcode workspaces add ~/work/fcode --pin
fcode workspaces open 2          # by list index
fcode workspaces open ~/work/other
```

Girdiler kanonikleştirilir, tekilleştirilir, en son kullanılan önce gelir ve en fazla 30 ile sınırlanır. `open` TUI'yi o çalışma alanında başlatır. Durum `~/.config/fcode/workspaces.json` içinde yaşar ve masaüstü çalışma alanı menüsü aynı dosyayı okur.

## Düzenleyici entegrasyonu

```bash
fcode acp --protocol 1          # Agent Client Protocol with the real engine
fcode acp --protocol 2
```

Ürün yolunda bir echo yürütücüsü yoktur: her ACP oturumu kendi journal'ına (`fcode-acp.sqlite3`) sahip gerçek bir fcode oturumuna eşlenir, aynı anda tek bir ön plan turu çalışır ve işbirlikçi iptal desteklenir. Ayrıntılar [Açık Standartlar](./standards.md) sayfasında.

## v1.0.6 dikey paketleri ve güvenli bildirimsel paneller

v2 manifesti isteğe bağlı `[vertical]` meta verisini, slash komutu `[[modes]]` ve `sidebar`, `inspector`, `topbar_badge` ve `workbench_tab` yuvalarında host tarafından oluşturulan `[[ui_panels]]` desteğini ekler. Paneller yalnızca bildirilen bir eklenti komutundan veya MCP aracından sınırlı schema_version=1 JSON'u döndürür (256 KiB sınırı, 15 saniye zaman aşımı). Vurgu renkleri `#RRGGBB` olarak doğrulanır; her değer kaçışlanır ve hiçbir eklenti HTML, CSS veya JavaScript'i değerlendirilmez. `POST /api/v1/sessions/{id}/vertical` üzerinden oturum başına etkinleştirme, doğrulanmış istem parçalarını enjekte eder, mod izin profilini uygular ve bildirilen MCP köprülerini ekler. Dikey MCP köprüleri kanonik oturum çalışma alanı `cwd` değerini devralır; panel kaynakları onay gerektiren oturumlarda güven gerektirir. Bkz. `examples/plugins/example-vertical` ve ADR 0017.

<figure class="shot">
  <img src="/demo/fcode-desktop-verticals-status-dark.webp" width="343" height="175" alt="fcode masaüstü Release Status durum defteri paneli, Ready to ship ve dört satır gösteriyor: Tests 14 / 14 passing, Review threads 0 open, Bundle delta -1.8 KB ve Workspace locks 1 held." loading="lazy" decoding="async" />
  <figcaption>Testler, inceleme dizileri ve çalışma alanı kilitleriyle Release Status durum defteri paneli.</figcaption>
</figure>
