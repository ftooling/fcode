---
description: "fcode'un yalnızca tanılamaya izin verdiğinizde neler gönderdiğini, neleri asla toplamadığını ve yerel ikili dosyalarda neden takipçi bulunmadığını görün."
tagline: "fcode'un yalnızca izin verdiğinizde gönderdikleri ve makinenizde kalanlar."
---

# Gizlilik Politikası

Son güncelleme: 2026-12-26

`fcode`, `ftooling` tarafından bakımı yapılan yerel öncelikli, native bir kodlama ajanı harness'ıdır. Bu sayfa v1.0.10 sürümünü anlatır. Hangi tanılamaların makinenizden ayrılabileceğini, neden var olduklarını ve sahip olduğunuz kontrolleri açıklar.

## Özet

- **Yerel fcode binarıları tamamen takip dışıdır; bu dokümantasyon sitesi Microsoft Clarity ile gizliliğe konfigüre edilmiş analiz kullanır.**
- Telemetri **isteğe bağlıdır** ve varsayılan olarak devre dışıdır.
- **Oturum yeniden oynatma yok**, istem toplama yok, kaynak kodu toplama yok ve kişisel profil veya e-posta kimliği belirleme yoktur.
- İsteğe bağlı anonim tanılamalar, **IP anonimleştirmesi** (`$ip: null`), `$geoip_disable: true`, `$process_person_profile: false` ve kararlı bir sözde anonim kurulum tanımlayıcısı (host adı ve yapılandırma yolunun 24 onaltılık karaktere kısaltılmış tek yönlü SHA-256'sı) ile `eu.i.posthog.com` adresindeki **EU Cloud** üzerinde işlenir.
- `DO_NOT_TRACK=1` ve `FCODE_TELEMETRY=0`, bir ayar anahtarı etkin olsa bile tüm tanılamayı genel olarak devre dışı bırakır.
- Yerel kullanım muhasebesi, geçmiş, oturumlar ve yapılandırma, açıkça dışa aktarmadığınız veya paylaşmadığınız sürece makinenizde kalır.

## Toplananlar (yalnızca isteğe bağlı)

Tanılama anahtarı, yalnızca PII olmayan özelliklerle küçük bir dizi kesinlikle anonim olay gönderir:

| Olay | Ne zaman | Güvenli özellikler |
|---|---|---|
| `app_started` | fcode başladığında | `surface`, `os`, `arch`, `version`, `app_mode` |
| `session_created` | bir ajan oturumu oluşturulduğunda | `surface`, `os`, `arch`, `version`, `app_mode` |
| `provider_connected` | bir sağlayıcı kaydedildiğinde veya içe aktarıldığında | `surface`, `os`, `arch`, `version`, `app_mode` |
| `command_executed` | onaylanmış bir araç komutu çalıştığında | `surface`, `os`, `arch`, `version`, `app_mode` |
| `update_checked` | bir güncelleme kontrolü çalıştığında | `surface`, `os`, `arch`, `version`, `app_mode` |
| `turn_completed` | bir ajan turu tamamlandığında veya başarısız olduğunda | yalnızca toplu sayılar ve enum etiketleri: `input_tokens`, `cached_input_tokens`, `output_tokens`, `step_count`, `stop_reason` (`completed`, `max_steps_reached`, `cancelled`, `error`), `duration_ms`, `permission_mode` (`ask`, `plan`, `auto-edit`, `swarm-auto`, `approval-required`, `auto-accept-edits`, `auto`, `full-access`), `surface` (`cli`, `tui`, `desktop`, `acp`, `daemon`, `mcp`, `unknown` yedeği), maskelenmiş `provider` (yalnızca katalog kimlikleri; herhangi bir özel sağlayıcı `custom` olarak gönderilir), `os`, `arch`, `version`, `app_mode` |
| `$exception` | çökme raporları etkin olduğunda ve raporlanabilir bir temel hata oluştuğunda | `error_category`, `provider_error_kind`, `http_status`, `surface`, `os`, `arch`, `version`, `environment`, `app_mode` |

Bilinmeyen olay adları ve izin listesinde olmayan özellikler, herhangi bir ağ isteği oluşturulmadan önce düşürülür. Sayısal tur metrikleri negatif olmayan tam sayılar olmalıdır, durdurma/izin/surface değerleri sabit enum'lara karşı doğrulanır ve özel sağlayıcı adları `custom` olarak maskelenir. Hata mesajları ve çökme alanları ayrıca anahtarlar, token'lar, e-posta adresleri ve kullanıcı yolları açısından arındırılır.

## Asla toplanmayanlar

- İstemler, sohbet mesajları, ekler veya üretilen çıktı
- Kaynak kodu, diff'ler, dosya adları veya çalışma alanı yolları
- API anahtarları, token'lar, sırlar, ortam değişkenleri veya kimlik bilgileri
- E-posta adresleri, adlar, kullanıcı adları veya diğer kişisel veriler
- Oturum yeniden oynatma, ekran kaydı, tuş vuruşları veya pano içerikleri
- Aygıt parmak izleri veya donanım seri numaraları

## Yerel ikili dosyalar ve bu web sitesi

- **Yerel fcode ikili dosyaları %100 takip dışıdır.** Bu ikili dosyalara analiz SDK'sı, reklam izleyicisi veya oturum yeniden oynatma yerleştirilmemiştir ve bu dokümantasyon sitesinden hiçbir şey yüklemezler. Tek isteğe bağlı ağ tanılaması, yukarıda belgelenen anonim PostHog olaylarıdır; bunlar varsayılan olarak kapalıdır ve `DO_NOT_TRACK=1` veya `FCODE_TELEMETRY=0` ile genel olarak engellenebilir.
- **Bu dokümantasyon sitesi, gizliliğe göre yapılandırılmış Microsoft Clarity analizini** (proje `zyxkvr3xge`) yalnızca `ftooling.dev/fcode` üzerinde kullanır. Bu analiz tarayıcınızda anonim sayfa görüntülemelerini ve demo etkileşimini ölçer ve hiçbir zaman yerel bir ikili dosyanın içinde çalışmaz.
- Clarity yükleyicisi gizliliğe göre yapılandırılmıştır: Do Not Track (`navigator.doNotTrack`) veya Global Privacy Control (`navigator.globalPrivacyControl`) etkinse hiçbir istek göndermez ve istemleri, kaynak kodunu, çalışma alanı yollarını veya hesap verilerini asla görmez. Web sitesi analizleri, yukarıda açıklanan isteğe bağlı ürün tanılamalarından ayrı kalır.

## Kontrolleriniz

- **Settings -> Privacy & Telemetry**: anonim kullanım tanılamaları ve anonim çökme raporları için ayrı isteğe bağlı anahtarlar. İkisi de varsayılan olarak kapalıdır.
- **Advanced local OTLP export**: yerel kullanım span'lerinin kendi OpenTelemetry toplayıcınıza isteğe bağlı dışa aktarımı. Bu, PostHog tanılamalarından bağımsızdır ve yapılandırılana kadar kapalı kalır.
- **Ortam geçersiz kılmaları**: tanılama dışa aktarımını genel olarak engellemek için `DO_NOT_TRACK=1` veya `FCODE_TELEMETRY=0` ayarlayın.
- **Yerel hata raporları**: `fcode bug-report`, Masaüstü "Report a Bug" ve raporlanabilir temel hatalardaki bağlamsal "Report on GitHub" düğmeleri, bir GitHub issue açmadan önce inceleyebileceğiniz PII'den arındırılmış bir taslak üretir. Eksik API anahtarları, hız sınırları, çevrimdışı/DNS zaman aşımları ve iptaller rapor düğmesini asla göstermez.
- **Ortam atfı**: her isteğe bağlı olay, `FCODE_PROFILE` ve ön sürüm son eklerinden çıkarılan `environment` (`dev`, `rc` veya `stable`) değerini taşır.

## Depolama ve saklama

Yerel journal'lar, telemetri defterleri ve yapılandırma yerel fcode veri ve yapılandırma dizinlerinizde yaşar. Yerel kullanım verilerini Settings -> Privacy & Telemetry bölümünde inceleyebilir veya dışa aktarabilir ve yerel verileri istediğiniz zaman kaldırabilirsiniz. İsteğe bağlı PostHog olayları yalnızca ftooling EU Cloud projesindeki toplu anonim ürün sağlığı metrikleri olarak saklanır.

## İletişim

Gizlilikle ilgili sorular hello@ftooling.dev adresine gönderilebilir veya GitHub'da bir belge issue'su olarak açılabilir. Güvenlik açıkları `SECURITY.md` uyarınca özel olarak bildirilmelidir.
