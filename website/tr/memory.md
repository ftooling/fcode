---
description: "fcode her oturumu yalnızca eklemeli yerel bir günlükte tutar, üzerine aranabilir bir bellek kurar; ikisini de CLI ya da uygulamadan inceleyebilirsiniz."
tagline: "fcode oturumları ve belleği nasıl saklar, arar ve incelemenize nasıl izin verir?"
---

# Bellek

Durum: v1.0.10. fcode, yalnızca eklemeli **oturum journal'ını** (her tur için doğruluk kaynağı) ve onun üzerine **CoALA bellek** katmanlarını yerel bir SQLite veritabanında, daemon'ın veri dizini altında WAL modunda tutar. Yerel bir SQLite **`TelemetryStore`** yapısı da yanlarında durur.

## Dört katman

| Katman | Tutulan |
|---|---|
| `working` | geçerli görev için kısa ömürlü durum |
| `episodic` | ne oldu: önceki çalıştırmalar, sonuçlar, kanıtlar |
| `semantic` | kod tabanı ve sözleşmeleri hakkında kalıcı gerçekler |
| `procedural` | burada nasıl çalışılır: komutlar, kurallar, tarifler |

Öğeler, dondurulmuş anlık görüntülerle yalnızca eklemeli bir işlem günlüğü (oplog) üzerinden yazılır, böylece bir bellek sessizce üzerine yazılmak yerine incelenebilir ve denetlenebilir.

## Arama altyapısı

- **FTS5**, journal'daki kullanıcı, asistan, araç ve hata metnini dizinler.
- **sqlite-vec**, 384 boyutlu gömme vektörleri saklar.
- **Karşılıklı sıra birleştirme (RRF)**, FTS ve vektör sıralamalarını tek bir sonuç listesinde birleştirir.

Gömme üretimi ayrı bir kaygıdır: depo vektörleri kabul eder ve Python bağımlılığı olmadan hibrit getirme çalıştırır. Journal araması (`memory search`) eşleşen olayları oturum kimlikleriyle döndürür; bellek araması katmanlardan öğeler döndürür.

## CLI

```bash
# remember something in the semantic layer (the default)
fcode memory remember "The health check lives in crates/api/src/health.rs"

# choose a layer explicitly
fcode memory remember --layer procedural "Run `just ci` before opening a PR"

# search the journal and memory
fcode memory search "health check"

# list a layer (default: semantic, up to 200 items)
fcode memory list
fcode memory list episodic

# inspect one item across all four layers
fcode memory inspect 019b3f2c-...

# destructive: refuses to run without --yes
fcode memory prune --layer working --yes
```

Alt komutlar: `remember`, `search`, `list`, `inspect`, `prune`. `prune` varsayılan olarak `working` katmanına yönelir ve `refusing to delete '<layer>' memory without --yes` mesajıyla çalışmayı reddeder (fail-closed).

## TUI ve masaüstü

```text
/memory remember <text>     store in the semantic layer
/memory search <query>      journal and memory hits in the overlay
/memory list                open the CoALA memory overlay
/memory prune               points at the CLI command; it never deletes silently
```

Masaüstünün **Memory** denetçi sekmesi etkin çalışma alanı için katman öğelerini ve arama sonuçlarını gösterir; `/memory` oraya geçer.

## HTTP API

| Uç nokta | Amaç |
|---|---|
| `GET /api/v1/memory?layer=&limit=` | bir katmanı listeler |
| `POST /api/v1/memory` | `{ "layer": "...", "content": "..." }` |
| `GET /api/v1/memory/search?q=` | hibrit arama |
| `GET /api/v1/memory/oplog?limit=` | yalnızca eklemeli işlem geçmişi (≤ 1000) |
| `DELETE /api/v1/memory/{id}` | bir öğeyi siler |

Hepsi `http://127.0.0.1:8899` adresindeki loopback daemon üzerinde çalışır. `FCODE_API_TOKEN` ayarlıysa `Authorization: Bearer <token>` ekleyin; daemon ayrıca loopback `Host`, `Origin` ve siteler arası kontrolleri uygular. [Güvenlik Modeli](./security.md) sayfasına bakın.

## Telemetri ve kullanım

`TelemetryStore`, token kullanımı ve sağlayıcı/model sayaçları için yerel bir SQLite deposudur. TUI veya masaüstünde `/usage` ile inceleyin; bir ağ toplayıcısı gerektirmez. OTLP dışa aktarımı isteğe bağlıdır ve varsayılan olarak kapalıdır: açıkça yapılandırmadığınız sürece fcode bir toplayıcıya hiçbir şey göndermez. İstem ve çıktı yakalama ayrıca `FCODE_OTEL_PROMPT_CAPTURE` ile isteğe bağlı kalır. Yapılandırılmış tüm sağlayıcı anahtarları saklanan kayıtlardan, span'lerden ve loglardan arındırılır ve telemetri verileri `workspace/.fcode/` yerine daemon'ın veri dizini altında kalır.

## Sınırlar

- **Prune yıkıcıdır** ve açık bir `--yes` gerektirir; TUI bunu sizin yerinize yapmayı reddeder.
- Arama sonuçları talimat değil kanıttır: model journal metnini bağlam olarak görür ve bellektekilerin hiçbiri araç politikasını atlamaz.
- Journal'ı tek bir daemon yazar. Çoklu yazıcı veya makineler arası eşitleme yoktur.
- Telemetri varsayılan olarak yereldir; OTLP dışa aktarımı ve istem yakalama da isteğe bağlıdır. Kimlik bilgisi arındırma sınırları için bkz. [Güvenlik Modeli](./security.md).

## v1.0.6 oturum notları

Oturum başına notlar aynı SQLite veritabanında, yalnızca eklemeli journal'ın yanında yaşar (`session_notes`, şema v5, oturumla birlikte basamaklı silme). `fcode notes list|add|delete|export`, TUI `/note` ve `/notes` ya da Masaüstü Denetçi Notları panelini kullanın. Notlar normalize edilir (120 karakterlik tek satırlık başlık, 10,000 karakterlik gövde, terminal kaçış dizileri çıkarılır) ve Markdown transkript dışa aktarımlarına eklenir. CoALA bellek katmanları paylaşılan uzun vadeli bilgi deposu olarak kalır; notlar tek bir oturumla sınırlıdır.

<figure class="shot">
  <img src="/demo/fcode-desktop-notes-panel-dark.webp" width="343" height="255" alt="fcode masaüstü Denetçi Notları paneli, başlık, zaman damgası, gövde ve Sil düğmeleriyle kaydedilmiş bir hız sınırı ara yazılım notunu ve bir sürüm kontrol listesini listeliyor." loading="lazy" decoding="async" />
  <figcaption>Kaydedilmiş oturum notlarıyla Masaüstü Denetçi Notları paneli.</figcaption>
</figure>
