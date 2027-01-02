---
description: "fcode v1.2.0 ve v1.1.0 sürüm notları; öne çıkanlar, düzeltmeler, güvenlik sertleştirmesi ve GitHub Releases bağlantıları."
tagline: "fcode v1.2.0 ve v1.1.0 için GitHub Releases bağlantılı sürüm notları."
---

# Sürüm Notları

Web için fcode sürüm notları,
[`CHANGELOG.md`](https://github.com/ftooling/fcode/blob/main/CHANGELOG.md)
dosyasından türetilmiştir. Kanonik değişiklik günlüğü ve etiketlenmiş tüm
derlemeler [GitHub Releases](https://github.com/ftooling/fcode/releases)
sayfasında yaşar. Bu sayfa fcode v1.2.0 sürümünü yansıtır.

## v1.2.0 (2027-01-02)

[v1.2.0 sürümü](https://github.com/ftooling/fcode/releases/tag/v1.2.0) ·
[v1.1.0 ile tam fark](https://github.com/ftooling/fcode/compare/v1.1.0...v1.2.0)

### Yeni özellikler

- **Depo `AGENTS.md` rehberliği.** Oturumlar `AGENTS.md` dosyasındaki depo rehberliğini yükler; oturum bazında açılıp kapatılabilir.
- **Uzak eşleştirme ve yetki kapsamıyla sınırlı cihaz erişimi.** Daemon, SPAKE2 eşleme, Ed25519 cihaz anahtarları, kapsam zorlaması ve `fcode remote` CLI komutlarını destekler.
- **İmzalı eklenti kataloğu ve `fcode packs`.** İncelenmiş dikey paketleri imzalı katalogdan kurun.
- **`fcode doctor --fix`.** İsteğe bağlı `--yes` onay akışıyla yönlendirmeli yerel onarımlar.
- **Sağlayıcı kurulumu oturum açma ve dayanıklı istekler.** `/connect` oturum açma akışlarını tamamlayabilir; sağlayıcı istekleri üst sınırı olan jitter'lı geri çekilme, yeniden deneme durum olayları ve deneme sayıları kullanır.
- **`models.dev` katalog eşitlemesi.** Bir eşitleme CLI'ı ve zamanlanmış iş akışı sağlayıcı model metadatasını güncel tutar.
- **Daha hızlı ve daha güvenli MCP başlangıcı.** Başlangıç önbellekli manifestler, engellemeyen başlatma ve tembel yeniden bağlanma kullanır.
- **Davranışsal değerlendirmeler ve araç doğruluk kontrolleri.** Eval koşucusu, gönderilen araç doğruluğu senaryolarını kapsar.
- **Hibrit bellek araması.** Bellek araması FTS5 sıralamasını yerel trigram yeniden sıralamasıyla birleştirir.
- **Araç zaman aşımı ve journal kaydı.** Araçlar varsayılan bir zaman aşımı uygular ve her araç çağrısı journal'a kaydedilir.
- **Eklenti host ve yaşam döngüsü uzantıları.** Dikey paketler UI uzantı noktaları ve eklenti yaşam döngüsü kancaları kazanır.
- **Çalışma alanı ön kontrolü ve doğrulama durumu.** Motor çalıştırmadan önce çalışma alanını kontrol eder ve tur durumunda doğrulama kontrollerini gösterir.
- **Skills aracı.** Keşfedilen beceriler `skills` aracı üzerinden sunulur.
- **Yerelleştirme ve sağlayıcı dizini.** Masaüstü ve web sitesi RTL altyapısı, daha geniş Farsça kapsamı ve aranabilir `/providers` katalog dizini kazandı.

### Düzeltmeler ve güvenlik sertleştirmesi

- **Handoff özetleri sınırlı kalır.** Tekrarlanan `/handoff` işlemleri çocuk oturum isteminde yalnızca en son handoff özetini tutar.
- **Güvenli daemon istek yolları.** Oturum ve kaynak kimlikleri her daemon istek yolunda kodlanır.
- **Masaüstü typecheck düzeltmesi.** `fcode desktop`, CSS yan etki içe aktarımları için `vite-env.d.ts` içerir.
- **Uzak HTTP koruması.** Kimliği doğrulanmış uzak hostlar uzak daemon HTTP koruması tarafından kabul edilir.
- **Telemetri kanal metadatası.** Telemetri izin verilen `install_channel` özelliğini gönderir.
- **TUI attach ve yerelleştirme.** `/attach` oturum kimlikleri kodlanır ve attach mesajları yerelleştirilir.
- **Bayat yazma koruması.** `write_file`, daha yeni içeriğin üzerine yazmak yerine bayat üzerine yazmaları reddeder.
- **Eklenti iş akışı iyileştirmeleri.** Eklenti açma/kapatma, yeniden yükleme, masaüstü eklenti görünümü davranışı ve alt dizin manifest yükleme düzeltildi.
- **CLI netliği.** CLI çıktısı bekleyen eklenti durumunu, boş oturum listelerini ve extensions ipucunu netleştirir.
- **Sürüm metadatası ve CI kapıları.** Sürüm manifestleri hizalı kalır, prerelease işleme açıktır, sürüm paritesi kontrolleri belge ve web sitesi metadatasını kapsar ve CI bir Gate toplayıcı işi ekler.
- **Sağlayıcı ve çalışma alanı güvenilirliği.** Boş argümanlı OpenAI uyumlu SSE araç çağrıları boş JSON nesnesine normalize edilir; yalıtılmış çalışma alanı oturumları native Win32 junction'lı sandbox güvenli bir `CARGO_HOME`, `--ro` ile özel cargo önbellek kökleri ve worktree bağlantı temizliği kullanır.

## v1.1.0 (2026-12-30)


[v1.1.0 sürümü](https://github.com/ftooling/fcode/releases/tag/v1.1.0) ·
[v1.0.10 ile tam fark](https://github.com/ftooling/fcode/compare/v1.0.10...v1.1.0)

### Yeni özellikler

- **Token düzeyinde asistan akışı.** OpenAI uyumlu ve Ollama yanıtları daemon
  SSE, IPC, ACP, TUI ve Masaüstü istemcilerine akar; journal yeniden denemeler
  ve iptaller boyunca doğruluk kaynağı olarak kalır.
- **Zengin tepsi açılır paneli ve canlı oturum satırları.** Masaüstü tepsisi en
  fazla beş etkin veya son oturumu durumuyla listeler, her birini terminalde
  açar veya sürdürür ve `ask` istemlerini hızlı bir panelden onaylar. Tamamlanan
  turlar ve onay istekleri pencere gizliyken de bildirim gönderir.
- **Tek oturumluk `--worktree` yalıtımı.** Yönetilen bir git worktree'sinde
  `fcode --worktree` çalıştırın, farkı inceleyin ve yalnızca onaydan sonra
  uygulayın.
- **İsteğe bağlı düzenleme sonrası LSP tanılamaları.** Bir dil sunucusu
  mevcutsa ve oturum kabuk komutları çalıştırabiliyorsa, düzenlemelerden sonra
  tanılamaları göstermek için daemon ortamında `FCODE_LSP=1` ayarlayın. Zaten
  çalışan bir daemon'u değişken ayarlı olarak yeniden başlatın.
- **ACP terminal oturum açma.** `fcode acp` bir terminal oturum açma yöntemi
  duyurur, `fcode acp --setup` sağlayıcı kurulumunu ACP bağlantısı dışında bir
  terminalde çalıştırır ve ACP v2 `auth/login` isteklerini geçersiz parametre
  hatasıyla reddederken `auth/logout` bağlantının kimlik doğrulama durumunu sona
  erdirir.
- **Her komut grubu için yardım.** Her komut grubu `--help` yanıtı verir ve yanlış
  yazılmış bir komut en yakın eşleşmeyi önerir.
- **npm, Homebrew veya Scoop ile kurulum.** Yayımlanan programlar platform
  paketleriyle npm, Homebrew ve Scoop için paketlenir.
- **Site ve belge önizlemeleri.** Sayfaların benzersiz açıklamaları ve önizleme
  görselleri vardır, ürün ekran görüntüleri yeniden yakalanmıştır ve yeni ekran
  görüntüleri ile diyagramlar İngilizce ve Türkçe rehber sayfalarını
  örneklendirir.

### Düzeltmeler ve güvenlik sertleştirmesi

- **Kurulu eklentiler etkinleştirilene kadar kapalı kalır.** Kullanıcı eklenti
  klasöründeki bir eklenti yalnızca `fcode plugins enable <id>` komutunu
  çalıştırdıktan sonra başlar. `<workspace>/.fcode/plugins/` altındaki çalışma
  alanı eklentileri, kullanıcı için kurulması gerektiği gerekçesiyle kapalı
  listelenir ve etkinleştirmek durum yazmaz.
- **Hızlı yeniden başlatmalar ölmekte olan journal sahibini bekler.** Daemon
  önceki motorun journal'ı kapatmasını en fazla beş saniye bekler, ardından canlı
  bir sahibi neyin tuttuğunu ve nasıl durdurulacağını söyleyen bir hatayla
  reddeder.
- **Her yüzey için tek veri klasörü ve tek yapılandırma klasörü.** Masaüstü,
  CLI, TUI, daemon ve MCP sunucusu aynı klasörlerde anlaşır; ikisi de mevcutsa
  `fcode doctor` ikinci eski klasörün nasıl açılacağını açıklar.
- **Daemon başlatan Windows CLI komutları borulu çıktıyı artık askıya almaz.**
  Daemon çağıranın borularından ayrık başlar ve `daemon.pid` dosyasını yalnızca
  hazır olduktan sonra yazar.
- **Depo politikası kuralları ve katı ret yolları.** `.fcode/policy.toml`
  çalışma alanına göreli yazma izin listeleri ve `hard_deny` yolları ekleyebilir;
  `.env*`, `.git`, `.fcode` ve `~/Library/Keychains` için yerleşik retler
  geçersiz kılınamaz; şablon dosyalarına (`.env.example`, `.env.sample`,
  `.env.template`) izin verilmeye devam edilir.
- **Linux sandbox'ı ağ kapalıyken TCP'yi reddeder.** Landlock,
  `allow_network` false olduğunda TCP bağlama ve bağlanmayı reddeder; UDP ve
  diğer soket aileleri açık kalır.
- **Eklenti denetimleri CLI ile daemon arasında eşleşir.** İkisi de aynı manifest
  doğrulamasını kullanır, böylece bozuk bir eklenti her yerde aynı şekilde
  bildirilir.
- **Masaüstü yükleyicisi export-bindings yardımcısını artık paketlemez.**
  Yalnızca geliştiricilere yönelik araçlar bir Cargo örneği olarak derlenir;
  sürüm yükleyicileri yalnızca masaüstü uygulamasını içerir (@HamedBahrami
  katkısıyla).
- **Masaüstü liste satırları listelerinin içinde kalır.** Uzun sağlayıcı katalog
  notları komşu satırların üzerine binmek yerine satır kaydırır; sağlayıcı,
  model, MCP ve uzantı listeleri notlarını masaüstü genişliklerinde İngilizce ve
  Türkçe olarak içerir.

## v1.0.10 (2026-12-28)

[v1.0.10 sürümü](https://github.com/ftooling/fcode/releases/tag/v1.0.10) ·
[v1.0.9 ile tam fark](https://github.com/ftooling/fcode/compare/v1.0.9...v1.0.10)

::: warning Ubuntu 24.04 kullanan Linux kullanıcıları
1.0.9 dahil olmak üzere bazı önceki fcode sürümleri, procps 4.0.4 harici
`kill -KILL -<pid>` biçimini yanlış okuduğu için bir MCP sunucusu kapatıldığında
veya bir eklenti komutu zaman aşımına uğradığında aynı kullanıcının diğer
süreçlerini sonlandırabiliyordu. 1.0.10 sürümüne güncelleyin.
:::

- **Süreç grubu sonlandırma tek bir paylaşılan yardımcı kullanır.** Süreç grubu
  sonlandırma artık, pid 0 ve 1'i reddeden tek bir paylaşılan
  `fcode-winjob::kill_process_group` yardımcısı üzerinden çekirdek `kill`
  sistem çağrısını kullanır; böylece MCP istemci kapatma/bırakma ve eklenti
  komutu zaman aşımları yalnızca çocuğun kendi süreç grubuna sinyal gönderir.
  Zaman aşımı sonlandırma, çocuk toplandıktan sonra artık bir süreç grubuna
  sinyal göndermez.
- **Windows masaüstü gizli bir konsol tutar.** Daemon gizli bir konsol tutar,
  böylece konsol çocukları (`git`, `wsl.exe`, `ssh`) artık görünür pencereler
  açmaz.
- **Belgeler.** Bir SSS, `SUPPORT.md` ve dikey paket rehberine bağlantı veren
  bir belge dizini eklendi (@zaiduuxd katkısıyla) ve `CONTRIBUTING.md`
  dosyasındaki yerel kurulum adımları düzeltildi.

## v1.0.6 (2026-12-23)

[v1.0.6 sürümü](https://github.com/ftooling/fcode/releases/tag/v1.0.6)

### Yeni özellikler

- **Dikey Paket manifesti v2.** Katı doğrulama, sınırlı bildirimsel paneller,
  Masaüstü ve TUI'de güvenli kaçışlı host çizimi, hassas vurgu temalandırması
  ve etkin paketler, paneller ve oturum başına dikey etkinleştirme için API uç
  noktaları.
- **Oturum başına dikey ve mod etkinleştirme.** Masaüstü, TUI ve API'de
  doğrulanmış sistem istemi enjeksiyonu, bildirilen MCP köprüsü bağlantısı, izin
  profilleri ve dikey eğik çizgi komutları.
- **Yerel oturum başına notlar.** SQLite taşıma v5 `session_notes`, CLI
  `fcode notes list|add|delete|export`, oturum notları HTTP API'si, TUI `/note`
  ve `/notes`, Masaüstü denetçi Notlar sekmesi ve döküm dışa aktarımlarına dahil
  notlar.
- **Ayrık daemon turları.** İstemler daemon'a ait arka plan görevlerinde çalışır;
  isteğe bağlı `async: true` onayı, tur durumu uç noktası ve istemci
  bağlantısı koptuğunda journal ve SSE yeniden oynatımıyla hayatta kalma vardır.
- **Çalışma alanı çapında depo mutasyon kilitleri.** Git worktree köküne göre
  anahtarlanmış kanonik depo mutasyon kilitleri; sınırlı kuyruk beklemesi,
  `workspace_lock_busy` yapılandırılmış hataları, süreçler arası danışma dosya
  kilitleri ve çökme güvenli bırakma.
- **Alt süreç ağaçları için Windows Job Object.** Harici MCP ve eklenti alt
  süreç ağaçları `KILL_ON_JOB_CLOSE` alır.

### Hata düzeltmeleri

- Masaüstü daemon başlatması Unix ve Windows'ta ayrılır; böylece pencereyi
  kapatmak etkin paylaşılan daemon turlarını artık kesmez, yeniden açmak sağlıklı
  daemon'a yeniden bağlanır ve journal durumunu yeniden oynatır.
- Marka paleti kanonik ftooling token'larıyla hizalandı, web sitesi OG sosyal
  önizlemesi ve `llms-full.txt` eşitlendi ve `fcode-docs` CLI konusu gerçek CLI
  yardımıyla eşitlendi.
- Modları, bildirimsel panelleri ve MCP köprü hattını kanıtlayan
  `examples/plugins/example-vertical` altında genel bir örnek dikey paket.

### Güvenlik ve hijyen

- Açık `runtime_mode`, `/permission` ve dikey mod profilleri için bir izin
  tavanıdır; panel MCP kaynakları onay gerektiren oturumlarda güven ister;
  loopback dışı HTTP bağları `FCODE_ALLOW_REMOTE_API=1` ve bir `FCODE_API_TOKEN`
  Bearer token'ı gerektirir; panel ve eklenti çalışma alanları yapılandırma ve
  veri klasörlerini reddeder; eklenti silme ve istem dosyası okumaları kanonik
  kapsama ve `O_NOFOLLOW` denetimlerini sıkılaştırır.
- Dikey paketler ve bildirimsel UI panelleri için ADR 0017, ayrık turlar ve
  çalışma alanı mutasyon kilitleri için ADR 0018 ile eklenti SDK'sı, oturum
  notları ve güvenlik modeli belge güncellemeleri.

## Seçili önceki sürümler

Her yama sürümü dahil tam liste için
[GitHub Releases](https://github.com/ftooling/fcode/releases) sayfasına bakın.

| Sürüm | Tarih | Özet | Sürüm sayfası |
|---|---|---|---|
| v1.0.9 | 2026-12-26 | Harcama üst sınırları, oturum devri, MCP araç başına geçişler, TUI `/attach`, tepsi Hafif Mod | [v1.0.9](https://github.com/ftooling/fcode/releases/tag/v1.0.9) |
| v1.0.8 | 2026-12-26 | Sistem tepsisi entegrasyonu, `fcode attach`, WebView2 boşta iyileştirmeleri, SSRF güvenli yönlendirmeler | [v1.0.8](https://github.com/ftooling/fcode/releases/tag/v1.0.8) |
| v1.0.7 | 2026-12-26 | İşletim sistemi sandbox yardımcısı, yerel Python'suz değerlendirme paketi, çok depolu yönlendirme, sıkılaştırılmış yükleyiciler | [v1.0.7](https://github.com/ftooling/fcode/releases/tag/v1.0.7) |
| v1.0.4 | 2026-12-21 | Adım bütçesi, duraklat ve devam et, tipli daemon hataları, UI cilası, genel ağaç temizliği | [v1.0.4](https://github.com/ftooling/fcode/releases/tag/v1.0.4) |
| v1.0.3 | 2026-12-20 | Sağlayıcı, masaüstü UX, gizlilik ve sürüm cilası | [v1.0.3](https://github.com/ftooling/fcode/releases/tag/v1.0.3) |
| v1.0.2 | 2026-12-20 | Masaüstü bağlam menüleri, `@` ile dosya referansları, güncelleme hapı, sürüm notları beslemesi | [v1.0.2](https://github.com/ftooling/fcode/releases/tag/v1.0.2) |
| v1.0.1 | 2026-12-19 | Tekrarlanabilir kıyaslama iş akışı ve Windows ölçüm düzeltmeleri | [v1.0.1](https://github.com/ftooling/fcode/releases/tag/v1.0.1) |
| v1.0.0 | 2026-12-18 | İlk genel sürüm: yerel Rust daemon, TUI, masaüstü uygulaması, MCP/ACP, bellek, `/swarm` | [v1.0.0](https://github.com/ftooling/fcode/releases/tag/v1.0.0) |

Kaynak notlar ve indirme sağlama toplamları için
[GitHub Releases](https://github.com/ftooling/fcode/releases) ve kanonik
[`CHANGELOG.md`](https://github.com/ftooling/fcode/blob/main/CHANGELOG.md)
sayfasına bakın.
