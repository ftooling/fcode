---
description: "fcode'un hangi açık protokol ve biçimleri kullandığını, her sürümün kodda nasıl sabitlendiğini ve projenin neyi desteklemediğini doğrulayın."
tagline: "fcode'un izlediği protokoller ve biçimler, denetleyebileceğiniz sabit sürümlerle."
---

# Açık Standartlar

Durum: v1.2.0. fcode, sahibi olmadığı protokolleri konuşur. Bu sayfa, ağaçta gerçekte neyin sabitlendiğini kaydeder: crate sürümleri `Cargo.lock` dosyasından, protokol sürümleri müzakere kodundan gelir; böylece iddiayı kaynağa karşı denetleyebilirsiniz.

## Standartlara uygunluk

| Standart | Durum | Yer |
|---|---|---|
| Cordis eklenti DI | Yetenek manifestli eklenti kapsayıcısı; yalnızca bildirilen ve verilen yetenekler enjekte edilir ve bildirilmemiş erişim güvenli tarafta kalıp reddedilir (fail-closed) | `crates/fcode-plugin` |
| Hermes Harness-Bench | Doğrulanmış v1.0.6 çalıştırmasında `7/7 (100.0%)` | `crates/fcode-bench`, `benchmarks/harness-bench-v1.0.6.json` |
| OpenTelemetry GenAI | `/usage` ile yerel SQLite `TelemetryStore`; OTLP dışa aktarımı isteğe bağlı ve varsayılan olarak kapalı; sırlar arındırılır | `crates/fcode-core/src/telemetry.rs` |
| `jiff` | Tüm tarih/saat işleri için 1.x; `chrono` `deny.toml` tarafından yasaklanmış | `Cargo.lock`, `deny.toml` |

v1.0.6 çalıştırması `benchmarks/results.json` ve `benchmarks/harness-bench-v1.0.6.json` içinde kayıtlıdır; sayılar ve yöntem [Kıyaslamalar](./benchmarks.md) sayfasında yaşar.

## Protokol yüzeyleri

| Protokol | v1.2.0 içindeki sürüm | Giriş noktası |
|---|---|---|
| **MCP** (Model Context Protocol) | `rmcp` 3.17.0 ile müzakere edilir; `2025-03-26`, `2025-06-18`, `2025-11-25`, `2026-07-28` destekler | `fcode mcp serve`, `fcode mcp <COMMAND>` |
| **ACP** (Agent Client Protocol) | `agent-client-protocol` 5.10.0; `--protocol 1` ve `--protocol 2` | `fcode acp --protocol 1\|2` |
| **HTTP + SSE** | loopback HTTP üzerinden JSON, yeniden oynatma ve canlı delta'lar için `text/event-stream` | `http://127.0.0.1:8899` |

Asistan yanıtları, OpenAI uyumlu ya da Ollama sağlayıcısı SSE döndürdüğünde
token token akar. Delta'lar istemcilere daemon SSE `event: delta` çerçeveleri,
IPC `AssistantDelta` bildirimleri, ACP `AgentMessageChunk` güncellemeleri, TUI
canlı baloncukları ve toplu işlenen Masaüstü çizimi olarak ulaşır. Akış
isteğine JSON yanıtı veren sağlayıcı delta üretmeden nihai yanıtı döndürür,
akış desteklemeyen diğer sağlayıcılar tek bir nihai mesaj gönderir ve her
istemci akan metni journal yanıtıyla uzlaştırır.

### MCP

`crates/fcode-mcp`, `rmcp` 3.17.0 üzerine kurulu stdio aracılığıyla gerçek bir MCP sunucusudur. Protokol sürümü `initialize` sırasında müzakere edilir: rmcp, bildiği her istemci tercihini, `2026-07-28` dahil ve ona kadar kabul eder. Sunucu `serverInfo.name = fcode-mcp` ve crate sürümüne eşit `serverInfo.version` bildirir.

Sunucunun sundukları:

| Araç | Amaç |
|---|---|
| `read` | `LINE#HASH` çapalarıyla bir dosyayı okur |
| `edit` | atomik çapalı değiştirme / silme / ekleme |
| `search` | gitignore farkındalıklı yol ve içerik araması |
| `policy` | çalışma alanı sınırlarını raporlar |
| `tool_search` | oturum yerelinde ertelenmiş araç keşfi |
| `worktree_create` / `worktree_list` / `worktree_remove` | yönetilen git worktree'ler |

- Araç şemaları `schema-lock.json` içinde SHA-256 ile kilitlenir, derleme ve test zamanında doğrulanır. Ertelenmiş araçlar genel olarak değil MCP oturumu başına açılır.
- Her yol oturum çalışma alanı köküne göre kanonikleştirilir.
- OAuth kaynak meta verileri HTTPS ve aynı kaynak olmalıdır; özel ve IMDS adresleri reddedilir.
- Stdio aktarımı yalnızca protokol çerçeveleri yazar: stdout'ta log gürültüsü yoktur.

::: warning Sunucu ve doğrulanmış istemci
fcode, stdio üzerinden MCP **sunucusunu** ve stdio, Streamable HTTP ve SSE aktarımlarına sahip gerçek bir harici MCP **istemcisini** sunar. Oturumlar statik `mcp.json` sunucularına artı host tarafından enjekte edilen oturum başına `mcp_servers` sunucularına bağlanır; araçlar `mcp__<server>__<tool>` ad alanındadır. Stdio sunucuları `approval-required` çalışma zamanı modunda `trust_mcp=true` veya `trusted=true` gerektirir. Uzak uç noktalar, aynı kaynak doğrulaması, DNS sabitleme ve özel ile IMDS adreslerinin reddiyle birlikte HTTPS kullanmalıdır (açık loopback HTTP/HTTPS sunucularına izin verilir). Statik `mcp.json` bağlantı hataları loglanır ve atlanır; host tarafından enjekte edilen geçici bağlantı hataları oturum oluşturmayı temiz biçimde başarısız yapar ve oturumlar bitince veya silinince tüm istemcileri kapatır. Crate ayrıca şema kilidini, SSRF korumasını ve yönetim komutlarını (`mcp add`, `toggle`, `inspect`, `remove`, `add-connector`) korur.
:::

### ACP

```bash
fcode acp --protocol 1
fcode acp --protocol 2
```

`--protocol` yalnızca `1` veya `2` değerini ayrıştırır, aksi halde `--protocol requires 1 or 2` hatası verir. Ürün yolunda bir echo yürütücüsü yoktur: her ACP oturumu kendi journal'ına (`fcode-acp.sqlite3`) sahip gerçek bir fcode oturumuna eşlenir, aynı anda tek bir ön plan turu çalışır ve işbirlikçi iptal desteklenir. ACP initialize yanıtları `args` değeri `["--setup"]` olan bir `terminal` kimlik doğrulama yöntemini yalnızca istemci terminal kimlik doğrulamasını etkinleştirdiğinde duyurur; `AUTH_REQUIRED` söz konusu yöntemi aynı koşulla taşır. `fcode acp --setup` çalıştırmak, bir sağlayıcıyı terminalde yapılandırmak için var olan etkileşimli sağlayıcı bağlama akışını (`fcode providers connect`) ACP bağlantısı dışında yürütür; TTY yoksa daemon başlatmadan `fcode providers connect <id>` veya `--key-env <ENV>` komutlarını yazdırır. ACP v2, terminal kurulumu bağlantı dışında çalıştığı için `auth/login` isteklerini geçersiz parametre hatasıyla reddeder; `auth/logout` ise kayıtlı sağlayıcı yapılandırmasını silmeden bağlantının kimlik doğrulama durumunu sona erdirir. Kullanılabilir model çözülemediğinde oturumlar ayakta kalır ve kurulum tamamlanıp ACP istemcisi sunucuyu yeniden başlatana kadar `AUTH_REQUIRED` (`-32000`) döndürür; API anahtarı gerektirmeyen erişilebilir bir yerel sağlayıcı ise kullanılabilir sayılır. Sağlayıcı kimlik bilgisi olmadan boş olmayan bir `FCODE_MODEL` motor yürütücüsünü seçer ve `AUTH_REQUIRED` yerine iç hatalar üretir.

## Sağlayıcı wire biçimleri

Özel sağlayıcılar `providers.toml` içinde beş wire türünden birini bildirir ve her tür gerçek bir üst kaynak spesifikasyonuna eşlenir:

| `wire` değeri | Spesifikasyon | Notlar |
|---|---|---|
| `openai_chat` | OpenAI Chat Completions | varsayılan; çoğu ön ayar tarafından da kullanılır |
| `openai_responses` | OpenAI Responses API | `openai` ön ayarı tarafından kullanılır |
| `anthropic_messages` | Anthropic Messages API | |
| `gemini_native` | Google Gemini `generateContent` | |
| `vertex` | Google Vertex AI `generateContent` | saf Rust Google Cloud ADC/OAuth2 |
| `ollama` | `openai_chat` için loopback takma adı | yerel loopback sunucuları tarafından kullanılır |

Adaptörler `reasoning_content` alanını turlar arasında korur (boş ama mevcut olanlar dahil), araç kimliklerini ve argümanlarını saklar, böylece motor araç mesajlarını yeniden oynatabilir; wire biçiminin desteklediği yerde metin ve muhakeme delta'larını akıtır ve adlandırılmış hata olaylarını kısmi bir sonuç kaydetmek yerine reddeder.

## Gözlemlenebilirlik

Motor, OpenTelemetry GenAI semantik kural alanlarını taşıyan `gen_ai.chat` adlı bir `tracing` span'i açar:

```text
gen_ai.operation.name        = "chat"
gen_ai.provider.name         = <provider>
gen_ai.request.model         = <route>
gen_ai.response.model        = <echoed or requested id>
gen_ai.conversation.id       = <session id>
gen_ai.usage.input_tokens    = ...
gen_ai.usage.output_tokens   = ...
```

İstem ve çıktı metni gizliliğe duyarlıdır ve `FCODE_OTEL_PROMPT_CAPTURE` ile isteğe bağlıdır: varsayılan olarak asla etkinleştirilmez.

Yerel bir SQLite `TelemetryStore`, token kullanımını ve sağlayıcı/model sayaçlarını izler ve `/usage` aracılığıyla sunulur. OTLP dışa aktarımı isteğe bağlıdır ve varsayılan olarak devre dışıdır; yalnızca açıkça yapılandırıldığında çalışır. Yapılandırılmış tüm sağlayıcı anahtarları saklanan telemetriden, span'lerden ve loglardan arındırılır.

::: note Yerel öncelikli
OTLP dışa aktarımı isteğe bağlı olarak yapılandırılmadıkça telemetri yerel `TelemetryStore` içinde kalır. Varsayılan bir ağ dışa aktarıcısı yoktur ve sessiz toplama yoktur.
:::

## Depolama

| Bileşen | Sürüm | Notlar |
|---|---|---|
| SQLite | `rusqlite` 0.44.0, paketlenmiş | WAL modu; sistem SQLite gerekmez |
| FTS5 | paketlenmiş | journal olayları üzerinde tam metin dizini |
| sqlite-vec | 0.1.9 | 384 boyutlu vektörler, tek denetlenmiş FFI kaydı |
| Getirme | RRF (`k = 60`) | FTS ve vektör sıralamalarını birleştirir |

Journal yalnızca eklemelidir, dondurulmuş bellek anlık görüntülerine sahiptir, journal başına bir yazıcı kilidi vardır (sembolik bağlantı takma adları dahil) ve IPC çerçeveleri 4 MiB ile sınırlıdır.

## Dil ve çalışma zamanı crate'leri

| Crate | Sürüm | Neden burada |
|---|---|---|
| `jiff` | 1.x (`Cargo.lock` içinde `1.1.1`) | tüm tarih/saat işleri; `chrono` `deny.toml` tarafından yasaklanmış |
| `rmcp` | 3.17.0 | MCP sunucusu, şema kilitleri, aynı kaynak doğrulaması |
| `gix` | 0.90.0 | depo okumaları ve worktree keşfi |
| `ratatui` | 0.30.2 (`crossterm` 0.29) | TUI; DECSET 2026 senkronize çıktı |
| `axum` | 0.8.9 | daemon HTTP (`http1`, `json`, `query`, `tokio` ötesinde varsayılan özellik yok) |
| `reqwest` | 0.12.28 | rustls üzerinden sağlayıcı HTTP |
| `tokio` | 1.55.0 | async çalışma zamanı |
| `utoipa` | 6.0.0 | daemon API'sinin OpenAPI açıklaması |
| Tauri | 2.13.1 | masaüstü kabuğu |

Araç zinciri tabanı: **Rust 1.90** (çalışma alanı `Cargo.toml` içindeki `rust-version`, edition 2024).

## Açıkça iddia edilmeyenler

- Çalışma zamanı bağımlılık ağacının hiçbir yerinde **Python yok ve LiteLLM yok**.
- **Electron yok**; masaüstü, sistem webview'ı ile Tauri v2'dir.
- **Varsayılan OTLP dışa aktarımı yok**: telemetri, isteğe bağlı OTLP dışa aktarımı açıkça yapılandırılmadıkça yerel SQLite'dır (yukarıya bakın).
- Journal'ın **makineler arası eşitlemesi yok**.

## Bir iddiayı doğrulama

```bash
# exact versions from the lockfile
grep -A1 '^name = "rmcp"' Cargo.lock
grep -A1 '^name = "gix"' Cargo.lock
grep -A1 '^name = "ratatui"' Cargo.lock

# the banned date/time crate
grep -n chrono deny.toml

# MCP protocol constants as compiled
grep -rn 'V_2026_07_28' ~/.cargo/registry/src/*/rmcp-3.17.0/src/model.rs
```
