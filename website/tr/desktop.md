---
description: "fcode masaüstü uygulamasını kullanın: pencere yerleşimi, Composer kısayolları, slash komutları, ayarlar, güncellemeler ve yerel servis günlüğü."
tagline: "Masaüstü uygulaması: yerleşim, kısayollar, ayarlar ve güncellemeler tek pencerede."
---

# Masaüstü Uygulaması

`fcode-desktop`, TUI'nin kullandığı aynı loopback daemon üzerinden çalışan TypeScript istemcili bir Tauri v2 uygulamasıdır. Bu sayfa v1.0.10 sürümünü anlatır. Her panel (transkript, diff, swarm grafiği, bellek, zamanlamalar) özel bir kopya değil, daemon durumunun bir yansımasıdır.

AppShell kalıcıdır. Yerleşim, açık sekmeler, kenar çubuğu durumu, denetçi seçimi ve terminal çekmecesi çalışma alanı değişimlerinden ve yeniden başlatmalardan sonra korunur; yeni bir pencere değil, aynı pencereyi geri alırsınız.

## Yerleşim

<figure class="shot">
  <img src="/demo/fcode-desktop-layout-dark.webp" width="1180" height="760" alt="fcode masaüstü penceresi: kenar çubuğu, üst çubuk, Composer, denetçi ve terminal çekmecesini gösteren 1 ile 5 arası kırmızı numaralı işaretler." loading="lazy" decoding="async" />
  <figcaption>Masaüstü kabuğu: 1 kenar çubuğu, 2 üst çubuk, 3 Composer, 4 denetçi, 5 terminal çekmecesi.</figcaption>
</figure>

1. **Kenar çubuğu**: yerel klasör seçiciyle çalışma alanı değiştirici, son ve sabitlenmiş çalışma alanları, açık sekmeler, dal ve daemon durumu, on yan sekme ve alt bilgide tema düğmesi.
2. **Üst çubuk**: oturum başlığı, kimliği ve durumu, swarm rozeti, izin rozeti ve yeni oturum düğmesi. Başlığa tıklamak yeniden adlandırma iletişim kutusunu açar (her oturum satırında ve `/rename` ile de var). Yeni oturumlar nötr bir başlıkla başlar; etkin model bu başlığı yanıtı engellemeden arka planda iyileştirir. Model adları burada yer almaz.
3. **Composer**: tam model rotası ve akıl yürütme eforu girdi alanında durur. Uzun sağlayıcı/model kimlikleri `...` ile kısaltılmaz, satır kaydırır. Seçici tam rota listesiyle yukarı doğru açılır.
4. **Denetçi**: Mission dosya kilitleri ve çakışmalarla canlı swarm ajan ağacını gösterir. Diff birleşik veya yan yana görünüm, filtre, kopyalama ve reddetme sunar. Bellek ve Snapshot diğer sekmelerdir.
5. **Terminal çekmecesi**: gerçek bir `portable-pty` kabuğu ve daemon log takibi.

<figure class="shot">
  <img src="/demo/fcode-desktop-diff-panel-dark.webp" width="430" height="307" alt="fcode masaüstü Denetçi Diff paneli, src/middleware/rateLimit.ts dosyasında hız sınırlayıcı düzenlemesini ve Unified ile Side-by-side denetimlerini gösteriyor." loading="lazy" decoding="async" />
  <figcaption>Hız sınırlayıcı ara yazılımındaki oturum düzenlemesini gösteren Denetçi Diff paneli.</figcaption>
</figure>

## Bağlam menüleri ve üzerine gelme eylemleri

- Proje satırları üzerine gelme veya klavye odağında `+` (o projede yeni oturum) ve `⋯` simgelerini gösterir. Sağ tıklamak yerelleştirilmiş proje menüsünü açar: Yeni oturum, Klasörü dosya yöneticisinde aç, Terminali burada aç, Proje yolunu kopyala, Ortamı değiştir, Git depolarını incele, Projeyi yenile ve Çalışma alanı listesinden kaldır (yıkıcı değil, diskteki dosyaları asla silmez).

<figure class="shot">
  <img src="/demo/fcode-desktop-context-menu-dark.webp" width="240" height="332" alt="fcode masaüstü kenar çubuğu: acme-api proje satırı ve sağ tık menüsü açık; New session, Open folder in file manager, Open terminal here, Copy project path, Switch environment, Inspect git repos, Refresh project ve Remove from workspace list." loading="lazy" decoding="async" />
  <figcaption>Yerelleştirilmiş proje menüsü için proje satırına sağ tıkla.</figcaption>
</figure>

- Oturum satırları Yeniden adlandır ve `⋯` gösterir. Sağ tıklama şunları sunar: Oturumu yeniden adlandır, Oturumu çoğalt / çatalla, Oturum kimliğini kopyala, Sürdürme komutunu kopyala, Transkripti dışa aktar (Markdown) ve onayla oturumu sil. `F2` yeniden adlandırır.
- Sohbet turları ve kod blokları şunları destekler: Mesajı kopyala (Markdown), Kodu kopyala, Düzenle ve yeniden gönder ve buradan çatalla; seçili metin Markdown olarak kopyalamayı sunar; metin alanları Kes, Kopyala, Yapıştır ve Tümünü seç işlemlerini korur.
- WebView2 tarayıcı menüsü uygulama genelinde bastırılır. Menüler 8px görünüm alanı payı içinde kalır ve klavye gezinmesini destekler (ok tuşları, Home/End, Enter, Escape, Shift+F10).
- Sol üst köşedeki wordmark `fcode` üzerinde durur ve üzerine gelme, odaklanma veya tıklamada `f*ckcode` sürümünü sıfır yerleşim kaymasıyla ve hareket azaltma desteğiyle açığa çıkarır.

## Klavye ve Composer

| Tuş | Eylem |
|---|---|
| <kbd>Enter</kbd> | gönderir (bir tur zaten çalışıyorsa kuyruğa alır) |
| <kbd>Shift</kbd>+<kbd>Enter</kbd> | yeni satır |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> / <kbd>Ctrl</kbd>+<kbd>P</kbd> | komut paleti |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> | yeni taslak oturum (ilk mesajda oluşturulur) |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd> | paylaşılan daemon üzerinde yeni bağımsız masaüstü penceresi açar |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | kenar çubuğunu açar/kapatır |
| <kbd>Ctrl</kbd>+backtick / <kbd>Ctrl</kbd>+<kbd>~</kbd> / <kbd>Ctrl</kbd>+<kbd>/</kbd> | terminali açar/kapatır |
| <kbd>Tab</kbd> | yazarken Swarm / ajan görünümünü açar/kapatır |
| <kbd>Shift</kbd>+<kbd>Tab</kbd> | izin modu arasında döner |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | akıl yürütme eforu arasında döner |
| <kbd>Esc</kbd> | çalışan turu durdurur veya palet/modal/menüyü kapatır |
| <kbd>↑</kbd> / <kbd>↓</kbd> palet içinde | seçimi taşır |

Composer yetenekleri:

- `/` yazmak açıklamalı slash menüsünü açar;
- `@` yazmak git tarafından izlenen ve yok sayılmayan dosyalar (`git ls-files`) üzerinde bulanık bir seçici açar; bir dosya seçmek `@path` ekler, bir çip gösterir ve gönderimde sınırlı bir dosya bağlam bloğu ekler;
- **＋ Attach** yerel iletişim kutusuyla dosya veya görüntü ekler;
- **▲ Swarm** swarm modalını açar (hedef, `max_parallel: 2`);
- **⌨ Terminal** PTY çekmecesini açar/kapatır;
- **■ Stop** bir tur çalışırken görünür.

Uygulamayı başlatmak veya **+ New** düğmesine basmak bir taslak çalışma alanı açar. Daemon'a boş bir oturum yazılmaz; ilk mesaj tam olarak bir gerçek oturum oluşturur. Bu davranış Playwright tembel oturum E2E testi kapsamındadır.

Eklenen dosyalar, isteme çalışma alanı yolları olarak ve önce okunmaları yönünde bir talimatla eklenir. Daemon tarafındaki yol politikası okumaları hâlâ oturum çalışma alanıyla sınırlar, bu yüzden çalışma alanının içinde bulunan dosyaları ekleyin.

## Slash komutları

Composer menüsü en yaygın Masaüstü komutlarını önerir ve `/api/v1/commands` aracılığıyla kaydedilen eklenti slash komutlarını ekler. Dağıtılan komutlar:

| Komut | Eylem |
|---|---|
| `/help`, `/clear` | yardımı gösterir, yerel transkripti temizler |
| `/model [route]` | rotayı değiştirir veya model seçiciyi açar |
| `/providers` | iki adımlı sağlayıcı sihirbazını açar |
| `/automations`, `/setup` | Otomasyonlar veya Genel ayarları açar |
| `/plugins` | Eklentiler ayarlarını açar |
| `/ask`, `/plan`, `/auto` | izin modunu ayarlar |
| `/rename [title]`, `/session` | etkin oturumu yeniden adlandırır, Oturum Bilgisini açar |
| `/undo` | en yeni kontrol noktalı düzenlemeyi geri alır |
| `/swarm [goal]` | swarm modalını açar veya bir swarm çalıştırması başlatır |
| `/memory [text]` | belleği gösterir veya metni hatırlar |
| `/copy [id\|resume\|details\|transcript]` | oturum meta verisini veya transkripti kopyalar |
| `/repos`, `/remote [id]`, `/env [id]`, `/import`, `/artifacts` | depoları yeniler, ortamı değiştirir, içe aktarıcıyı veya artifact'ları açar |
| `/language [en\|tr]`, `/usage`, `/telemetry`, `/theme [id]`, `/update`, `/bug-report [notes]` | dil ayarı, telemetri, tema, güncelleme kontrolü, hata raporu |

Bilinmeyen slash satırları ajana sıradan istem metni olarak gönderilir.

::: note İzin modları gerçek bir sunucu tarafı kapısıdır
Masaüstü son modu `localStorage` içinde yerel varsayılan olarak tutar (yeni oturumlar `auto-edit` ile başlar) ve `POST /api/v1/sessions/{id}/permission` isteğine gönderir. Daemon'un `PermissionRegistry` yapısı bunu, herhangi bir araç çalışmadan önce dağıtıcı içinde uygular:

| Mod | `read_file` `search` `web_fetch` `docs_lookup` | `edit_file` `write_file` `delete_file` | `run_command` `project_diagnostics` |
|---|---|---|---|
| `ask` | izin verilir | **etkileşimli onay** | **etkileşimli onay** |
| `plan` | izin verilir | reddedilir | reddedilir |
| `auto-edit` | izin verilir | izin verilir | izin verilir |
| `swarm-auto` | izin verilir | izin verilir | izin verilir |

<figure class="shot">
  <img src="/demo/fcode-desktop-approval-dark.webp" width="430" height="258" alt="fcode masaüstü onay kartı: apps/desktop/src/main.ts üzerinde bir edit_file çağrısı, açılmış JSON argümanları ve Allow once, Allow session, Deny ile Hide args düğmeleri." loading="lazy" decoding="async" />
  <figcaption>Argümanları açılmış bir ask modu onay kartı.</figcaption>
</figure>

`ask` modunda motor `ApprovalRequested` olayını journal'a yazar, masaüstü Bir kez izin ver / Oturumda izin ver / Reddet / Argümanları incele seçeneklerini gösterir ve gönderim yalnızca `ApprovalResolved` sonrasında gerçekleşir. Reddetme dağıtıcıyı asla çağırmaz. Tam sınır için bkz. [Güvenlik Modeli](./security.md).
:::

::: note Akıl yürütme eforu
Efor etiketi oturum rotasında `#variant` son eki olarak saklanır (`openai/gpt-5.2#high`). Wire isteği yalın model kimliğini kullanır: varyant bir istemci ipucudur ve HTTP çağrısından önce çıkarılır.
:::

## Ayarlar merkezi

Ayarlar; sağlayıcıları, modelleri, MCP sunucularını, eklentileri, becerileri ve zamanlamaları tek kenar çubuğunda toplar.

<figure class="shot">
  <img src="/demo/fcode-desktop-settings-providers-dark.webp" width="423" height="1024" alt="fcode masaüstü Settings Providers paneli: Demo, OpenAI, Anthropic, Google Gemini, OpenRouter, Ollama (Local), Mock Provider, Vultr, Google Vertex AI ve Amazon Bedrock satırları wire protokolü, Ready veya Offline durumu, anahtar sayısı ve Manage eylemleriyle listeleniyor." loading="lazy" decoding="async" />
  <figcaption>Ayarlar, Sağlayıcılar: her kayıtlı sağlayıcı protokolünü, hazır durumunu, anahtar sayısını ve Yönet eylemini gösterir.</figcaption>
</figure>

- **Sağlayıcı kataloğu**: iki adımlı sağlayıcı sihirbazının (`/providers` veya **Connect Provider**) arkasındaki aranabilir 330 sağlayıcılık liste, ön ayarlar ve özel uç noktalar; aynı doğrulanmış `providers.toml` yolu üzerinden yazar.
- **Özel sağlayıcı formu**: ad, temel URL, API anahtarı ortam değişkeni, wire protokolü (`openai_chat`, `openai_responses`, `anthropic_messages`, `gemini_native`, `vertex`), sohbet modelleri ve görüntü modelleri. `~/.config/fcode/providers.toml` dosyasına dokunmadan önce adı, URL'yi, ortam değişkenini ve model listesini denetleyen doğrulanmış bir Tauri komutuyla yazılır. Değişiklikleri yüklemek için daemon'u yeniden başlatın.
- **Modeller**: tam genişlikte araç çubuğu (arama, yalnızca hazır filtresi, sayaç, + Connect Provider); sağlayıcıya göre gruplanmış, tek bir temiz model adı, sağlayıcı/bağlam/yetenek rozetleri ve tek bir Varsayılan göstergesi ya da Varsayılan Yap eylemi içeren satırlar; varsayılan model ve rol başına geçersiz kılmalarla özel bir Dinamik Swarm Yönlendirme kartı.
- **MCP**: CLI'ın düzenlediği aynı `mcp.json` kayıt defteri, `/api/v1/mcp` üzerinden. Sunucuları iki sekmeden ekleyin: **Local (stdio)** ve **Remote (HTTP/SSE)**; env/headers/scope/project alanları **Advanced** altında. Liste Ready/Offline durumunu, aktarım/kimlik doğrulama rozetlerini ve açma/kapatma ile kaldırma eylemlerini gösterir.
- **Denetçi**: Snapshot paneli `GET /api/v1/sessions/{id}/mcp` üzerinden canlı bağlı oturum MCP sunucularını ve araçlarını gösterir; ayrıca `runtime_mode`, `system_prompt_append`, `max_steps`, `max_tokens`, `trust_mcp`, geçici `mcp_servers` ve tur başına `max_steps` / `max_tokens` / `model` geçersiz kılmaları için daraltılabilir bir **Advanced session options** formu içerir. Varsayılan Composer sade kalır.
- **Ham yapılandırmayı aç**: MCP, eklentiler ve sağlayıcı panelleri arkalarındaki tam `mcp.json` / `plugins.json` / `providers.toml` dosyasına bağlantı verir; doğrulanmış uygulama içi düzenleyici, **Open in system editor** ve klasörü açma sunar. Ham dosya doğruluk kaynağıdır; her kayıt onu yeniden doğrular ve geçersiz bir dosya yarı yarıya uygulanmak yerine reddedilir.
- **Bellek**: ekleme ve silme eylemleriyle aranabilir çalışma alanı anlamsal belleği.
- **Beceriler, eklentiler, bağlayıcılar**: [Uzantılar](./extensions.md) sayfasında anlatılan uzantı yüzeyleri için keşif ve yönetim; Eklentiler ve Beceriler sekmeleri arasında temiz biçimde ayrılmıştır.
- **Zamanlamalar**: güvenli tarafta kalıp reddeden (fail-closed) cron işlerini ekleyin, listeleyin, etkinleştirin, devre dışı bırakın, kaldırın.
- **Dil**: EN/TR anahtarı. `/language` oturumlar arasında kalıcı olarak değiştirir.
- **Otomasyon Planlayıcısı**: doğal dildeki hedeflerden rutinler planlayın. TUI veya masaüstünden `/automations` ile açın. Otomasyon rutinlerini oluşturun, listeleyin, çalıştırın, açıp kapatın ve kaldırın.
- **Telemetri**: `sqlite-vec` (v0.1.9) + FTS5 RRF (`k=60`) içeren yerel SQLite deposu. `FCODE_OTEL_PROMPT_CAPTURE` ile isteğe bağlı OTLP dışa aktarımı. `/usage` oturum başına token tüketimini gösterir.
- **Tema**: Açık/Koyu sistem anahtarları, oturum başına kalıcıdır.

## Güncellemeler, profiller ve raporlama

- **Profiller:** `FCODE_PROFILE=dev|rc|stable` (veya `fcode --profile dev`) yapılandırmayı, veriyi, IPC soketlerini ve loopback portlarını yalıtır. `dev` `fcode-dev` ve `8900` portunu kullanır; `rc` `fcode-rc` ve `8898` portunu kullanır; `stable` `fcode` ve `8899` değerlerini korur.
- **Güncelleme kanalı ve arka planda indirmeler:** Ayarlar -> Güncellemeler varsayılan stable kanalını ve isteğe bağlı bir sürüm adayı kanalını sunar. Otomatik indirme etkinken (varsayılan), algılanan bir güncelleme arka planda SHA-256 özetini indirir ve doğrular; sağ üstteki rozette ve Ayarlar'da canlı ilerleme gösterilir. Çalışan sürüm veya kanal değiştiğinde önbellek girdileri geçersiz kılınır.
- **Güncellemek için yeniden başlat:** Uygulamadan önce Masaüstü pencere sınırlarını, açık çalışma alanlarını, etkin oturumu, dil ayarını, temayı ve bir `just_updated_from` işaretini kalıcı hale getirir. Windows sahip olduğu `fcode-daemon.exe` sürecini kapatır, doğrulanmış NSIS yükleyicisini ayrılmış bir trambolin aracılığıyla sessizce çalıştırır ve uygulamayı yeniden başlatır; Linux ve macOS doğrulanmış artifact'ı sessizce çıkmak yerine açık talimatlarla açar. Sonraki başlatma önceki oturumu geri yükler ve yerelleştirilmiş bir Yenilikler görünümünü bir kez gösterir.
- **GitHub üzerinde bağlamsal rapor:** raporlanabilir temel hatalara (daemon bağlantısının kopması, güncelleyici doğrulama/uygulama hatası, SQLite/journal çakışması, beklenmeyen sağlayıcı yanıtı ayrıştırma hatası, işlenmeyen renderer hatası) ait hata kartları ve afişler, PII'den arındırılmış hata raporu önizlemesine ve önceden doldurulmuş GitHub issue bağlantısına bağlı yerelleştirilmiş bir GitHub'da Raporla düğmesi gösterir. Eksik/geçersiz API anahtarları, hız sınırları, çevrimdışı/DNS zaman aşımları ve iptaller düğmeyi asla göstermez.

## Terminal ve daemon logu

<figure class="shot">
  <img src="/demo/fcode-desktop-terminal-dark.webp" width="380" height="250" alt="fcode masaüstü terminal çekmecesi: Terminal ve Daemon log sekmeleri ile başlatma, loopback dinleme adresi, hazır MCP sunucusu, çalışma alanı, uygulanan düzenleme ve test sonuçlarını gösteren daemon log satırları." loading="lazy" decoding="async" />
  <figcaption>Daemon log sekmesi açık terminal çekmecesi.</figcaption>
</figure>

Terminal seçili çalışma alanında sabit bir program çalıştırır: Windows'ta `powershell.exe`, diğer yerlerde `bash`. Çağıranlar bir program yolu enjekte edemez. **Daemon log** sekmesi `daemon.log` dosyasını takip eder; bir şey başarısız olduğunda `fcode doctor` da oraya işaret eder.

## Derleme

```bash
pnpm --dir apps/desktop install
pnpm --dir apps/desktop build
pnpm --dir apps/desktop tauri build
```

Windows sidecar ve yükleyici hattı:

```bash
just desktop-win     # xwin build of fcode/fcode-daemon/fcode-tui/fcode-mcp + NSIS bundle
just stage-win       # stage binaries and fcode_1.0.10_x64-setup.exe for inspection
just visual-verify   # screenshot the running app for the PR evidence
```

Gereksinimler: Windows'ta WebView2; Linux'ta WebKitGTK 4.1 ve GTK 3 geliştirme paketleri; webview için Node 22+ ve `pnpm`.

## Güvenlik sınırı

- Tauri komutları yalnızca loopback `/api/v1` yollarına izin verir; `..`, `://` ve boşluk reddedilir ve webview asla bir host veya şema seçmez.
- `set_workspace` mevcut bir dizini kanonikleştirir.
- `list_files` `.git`, `target` ve `node_modules` dizinlerini filtreleyen, sınırlı ve ignore farkındalığına sahip bir yürüyüş kullanır.
- Masaüstü webview yalnızca `http://127.0.0.1:8899` ile konuşur.

Artık risklerin tam listesi, ön yüzün neden güvenilir kod olarak kalması gerektiği dahil, [Güvenlik Modeli](./security.md) sayfasındadır.

## v1.0.6 dikey paneller, notlar ve ayrık daemon

Masaüstü, etkin dikey paketleri üst çubuk rozeti, denetçi sekmesi, kenar çubuğu paneli ve sohbet workbench şeridi olarak kaçışlı bildirimsel şablonlarla ve cerrahi bir `--vertical-accent` CSS değişkeniyle işler. Denetçi Notları sekmesi oturum başına notları transkriptlerle birlikte ekler, siler ve dışa aktarır. Tauri kabuğu `fcode-daemon` sürecini ayrık başlatır ve yeniden açılışta sağlıklı bir daemon'u yeniden kullanır; turlar daemon'a ait görevlerde yürütülür, böylece pencereyi kapatmak etkin bir turu kesmez ve yeniden açmak kalıcı journal'ı yeniden oynatır.

<figure class="shot">
  <img src="/demo/fcode-desktop-notes-panel-dark.webp" width="343" height="255" alt="fcode masaüstü Denetçi Notları paneli, başlık, zaman damgası, gövde ve Sil düğmeleriyle kaydedilmiş bir hız sınırı ara yazılım notunu ve bir sürüm kontrol listesini listeliyor." loading="lazy" decoding="async" />
  <figcaption>Kaydedilmiş oturum notlarıyla Masaüstü Denetçi Notları paneli.</figcaption>
</figure>
