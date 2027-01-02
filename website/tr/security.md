---
description: "fcode'u güvende tutan sınırları okuyun: açık model listeleri, kısıtlı komut ve dosyalar, ağ denetimi, izinler ve kod imzalama politikası; v1.2.0 imzasız."
tagline: "İzole komutlar, izinler, izin listeleri ve kod imzalama politikası; v1.2.0 imzasız."
---

# Güvenlik Modeli

Bu sayfa v1.2.0 kodunda var olan sınırları anlatır: arzu edilen kontrolleri değil. Tam sözleşme [`docs/SECURITY_MODEL.md`](https://github.com/ftooling/fcode/blob/main/docs/SECURITY_MODEL.md) dosyasında yaşar.

## Kod imzalama politikası

- **Roller:** bakımcılar kaynağın, sürüm iş akışının ve imzalama onaylarının sahibidir; GitHub Actions etiketli sürüm çıktılarını oluşturur; SignPath Foundation kod imzalamayı inceler ve onaylar.
- **İş akışı:** `.github/workflows/release.yml`, sabitlenmiş action'larla, en az ayrıcalıklı izinlerle ve yayımlanmış `SHA256SUMS.txt` sağlama toplamlarıyla etiketli commit'lerde sürüm çıktıları oluşturur.
- **Durum:** SignPath Foundation fcode'u [SignPath.io](https://signpath.io/) üzerinden ücretsiz kod imzalama için onayladı, sertifika [SignPath Foundation](https://signpath.org/) tarafından sağlanır. Test imzalama CI'ı (`.github/workflows/signpath-test.yml`, yalnızca `workflow_dispatch`) kendinden imzalı test sertifikasıyla etkindir. Üretim Authenticode imzalaması, SignPath HSM sürüm sertifikası verildiğinde ve `SIGNPATH_RELEASE_ENABLED` sürüm değişkeni etkinleştirildiğinde devreye girer. v1.2.0 sürüm çıktıları imzasızdır ve SHA-256 sağlama toplamlarıyla (`SHA256SUMS.txt`) doğrulanır.
- **Gizlilik:** [https://ftooling.dev/fcode/tr/privacy](https://ftooling.dev/fcode/tr/privacy).

## Güven sınırları

```text
untrusted:    model output, provider responses, repository content,
              MCP tool schemas, fetched web pages, plugin manifests,
              natural-language automation plans
semi-trusted: local user, editor/ACP client, desktop webview
trusted:      daemon process, journal, built-in allowlist, policy root
```

Model, yolları, komutları veya modelleri serbestçe seçmek konusunda **güvenilir değildir**. Her yan etki daemon tarafındaki bir kapıdan geçer. Yol politikası, shell izin listesi ve sandbox, SSRF kontrolleri, eklenti yetenek kontrolleri ve otomasyon planlama hepsi güvenli tarafta kalıp reddeder (fail-closed): reddedilen bir çözümleme veya eksik bir yetenek, işlemi daha zayıf bir yola düşmek yerine durdurur.

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/tool-call-path-dark-tr-phone.svg" width="360" height="772" />
    <img src="/diagrams/tool-call-path-dark-tr.svg" alt="Her araç çağrısında olan beş adım diyagramı: solda beş adım: önce kayıt, onay (sorma modu), rol, mod ve eklentiler, kurallar ve sandbox, sonuç günlüğe; sağda plan ve ret, güvenli hata ve çökme sonrası notları. Model çıktısına güvenilmez; kontrol edilemeyen istek reddedilir." width="1120" height="760" loading="eager" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/tool-call-path-light-tr-phone.svg" width="360" height="772" />
    <img src="/diagrams/tool-call-path-light-tr.svg" alt="Açık temada Her araç çağrısında olan beş adım diyagramı: solda beş adım: önce kayıt, onay (sorma modu), rol, mod ve eklentiler, kurallar ve sandbox, sonuç günlüğe; sağda plan ve ret, güvenli hata ve çökme sonrası notları. Model çıktısına güvenilmez; kontrol edilemeyen istek reddedilir." width="1120" height="760" loading="eager" decoding="async" />
  </picture>
  <figcaption>İstek ilk olarak günlüğe yazılır; kullanıcı retleri gönderimden önce durur, plan retlerini dağıtıcı verir, sandbox kurulamazsa komut çalışmaz (çıkış kodu 126) ve yarım kalan istekler belirsiz sayılıp yeniden çalıştırılmaz.</figcaption>
</figure>

## Kimlik bilgileri

- Anahtarlar ortam değişkenlerinden gelir (bir ön ayarın `OPENAI_API_KEY` veya `ANTHROPIC_API_KEY` gibi değişkeni ya da özel bir sağlayıcının ortam değişkeni adı).
- `ApiKey` arındırılmış bir `Debug` uygulamasına sahiptir ve serileştirilemez.
- Sağlayıcı HTTP hataları yanıt gövdesini dışarı vermez, böylece bir üst kaynak loglara bir kimlik bilgisini yankılayamaz.
- Shell alt süreçleri arındırılmış bir ortam alır: `API_KEY`, `TOKEN`, `SECRET`, `PASSWORD`, `CREDENTIAL`, `SSH_AUTH_SOCK` veya `OPENCODE*` içeren değişkenler kaldırılır.
- `~/.config/fcode/secrets.env` operatörün sahip olduğu `600` modundadır; daemon onu yalnızca yapılandırılmış ortam değişkeni adları için operatöre ait bir kimlik bilgisi araması olarak okur (asla bir çalışma alanından ve asla commit edilmez). `DO_NOT_TRACK=1` ve `FCODE_TELEMETRY=0` tanılama dışa aktarımını genel olarak devre dışı bırakır.
- Çoklu anahtar yalıtımı: yapılandırılmış her sağlayıcı anahtarı bir sır olarak izlenir ve yalnızca etkin rotanın anahtarı değil, loglarda, hatalarda, journal alıntılarında, telemetride ve eklenti çıktısında arındırılır.
- Sağlayıcı, eklenti ve otomasyon yapılandırması, `workspace/.fcode/` dışında fcode'un veri/yapılandırma dizinlerinde yalıtılır; depo dosyaları host yapılandırmasını enjekte edemez veya anahtarları okuyamaz.

## Model izin listesi

- Her sağlayıcı açık bir model listesi taşır; politika yapılandırma yüklemesinde oluşturulur ve her istekten önce tekrar denetlenir.
- Reddedilen bir model, bir HTTP isteği oluşturulmadan önce `ModelNotAllowed` üretir.
- Özel bir sağlayıcı yerleşik bir sağlayıcı adını kullanamaz ve kendi açık model listesini bildirmelidir.
- Ön ayarlar yalnızca sizin kimlik bilginizle (veya loopback üzerinde) kaydolur ve güvenlik sınırı değil, düzenlenebilir varsayılanlardır. `FCODE_DISABLE_PRESETS=1` onları kapatır.
- Sessiz yedek yok: bir rota değişikliği açık bir `RouteChanged` olayıdır ya da kullanıcının görebileceği bir hatadır.

## Cordis eklenti yetenek sandbox'ı

Eklentiler `crates/fcode-plugin` Cordis bağımlılık enjeksiyonu kapsayıcısı içinde çalışır:

- Her eklenti bir yetenek manifesti bildirir; yalnızca manifestte bildirilen ve host tarafından verilen yetenekler enjekte edilir.
- Bildirilmemiş veya verilmemiş yetenek erişimi güvenli tarafta kalıp reddedilir.
- Eklenti araçları ve kancalar yine de çalışma alanı yol politikasından, shell sınırından, SSRF korumasından, oturum izin modundan ve onay kapısından geçer.
- Eklenti yapılandırması ve durumu `workspace/.fcode/` dışında yaşar; sağlayıcı anahtarları eklenti bağlamına asla enjekte edilmez ve arındırılmış kalır.

## Doğal dil otomasyonları

Doğal dil otomasyon istekleri, herhangi bir şey kaydolmadan önce açık bir iş spesifikasyonuna planlanır:

- Planlayıcı önerilen `cwd` değerini çözer ve gösterir; bu, onaylı bir çalışma alanı kökü içinde mevcut, kanonik bir dizin olmalıdır. Dizin dolaşma, sembolik bağlantı kaçışları ve kanonikleştirme hataları güvenli tarafta kalıp reddedilir.
- Bir otomasyonu kaydetmek, güncellemek veya etkinleştirmek açık kullanıcı onayı gerektirir; planlama asla sessizce iş zamanlamaz veya yürütmez.
- Zamanlanmış çalıştırmalar yine oturum izin modunu ve onay kapısını kullanır ve bozuk zamanlamalar veya bozuk otomasyon dosyaları güvenli tarafta kalıp reddedilir.

## Dosya sistemi politikası

Her araç çağrısı kanonik oturum çalışma alanını taşır. Dağıtıcı:

1. o kök için bir `Policy` oluşturur;
2. mevcut yollar için hedefi `canonicalize` ile çözer: bir ret, çözülmemiş sözcüksel bir yola düşmek yerine işlemi durdurur;
3. `..` değerini köke göre sözcüksel olarak normalize eder ve ondan çıkacak herhangi bir dizin dolaşmasını reddeder;
4. bozuk sembolik bağlantıları ve kök dışındaki sembolik bağlantı hedeflerini reddeder;
5. işlemi yalnızca yetkilendirmeden sonra gerçekleştirir.

Yazmalar atomiktir ve CRLF'yi korur. Araç çıktısı sınırlıdır. Oturum çalışma alanları mevcut olmalı ve kanonik olarak çözümlenebilmelidir. Uzak WSL/SSH oturumları hedef POSIX çalışma alanını journal'da tutar ve `run_command`, `git_*`, `read_file`, `search`, `list_dir` ve `glob_files` araçlarını shell'den alıntılanmış argümanlarla ve o çalışma alanına yol sınırlamasıyla bağlı hedef ortam üzerinden yönlendirir.

Regresyon testleri `newdir` mevcut değilken `newdir/../../outside.txt` durumunu, mutlak ve göreli dizin dolaşmayı, sembolik bağlantı kaçışlarını, yazma kaçışı olarak kullanılan bozuk sembolik bağlantıları ve yazmaların devre dışı olduğu modu kapsar.

## Oturum izin modları

Her oturum dört moddan birini taşır; bu mod `PermissionRegistry` içinde tutulur ve `GET`/`POST /api/v1/sessions/{id}/permission` aracılığıyla okunur veya yazılır. Dağıtıcı modu swarm rol denetiminden sonra ve herhangi bir aracı çözmeden önce denetler:

| Mod | Okuma araçları | `edit_file` / `write_file` | `run_command` / `project_diagnostics` |
|---|---|---|---|
| `ask` | izin verilir | **etkileşimli onay** | **etkileşimli onay** |
| `plan` | izin verilir | reddedilir | reddedilir |
| `auto-edit` | izin verilir | izin verilir | izin verilir |
| `swarm-auto` | izin verilir | izin verilir | izin verilir |

- Okuma araçları `read_file`, `search`, `web_fetch`, `docs_lookup` araçlarıdır.
- Kayıtlı modu olmayan bir oturum varsayılan olarak `auto-edit` kullanır, böylece bir daemon yükseltmesi uçuş halindeki bir iş akışını asla sessizce kilitlemez.
- API, `auto-edit` için `auto` / `auto_edit` ve `swarm-auto` için `swarm` / `swarm_auto` kabul eder; başka her şey ``unknown permission mode `<value>` `` hatasıyla başarısız olur.
- `ask` modunda motor `ApprovalRequested` olayını tam argümanlarla journal'a yazar ve Bir kez izin ver / Oturumda izin ver / Reddet seçeneklerini bekler. Reddetme başarısız bir araç tamamlanması yazar ve dağıtıcıyı asla çağırmaz. `plan` retleri modelin görebileceği görünür araç hataları olarak kalır; tur devam eder.
- Swarm salt okunur rol denetimi **ilk** çalışır, böylece salt okunur olarak işaretlenmiş bir planlayıcı veya eleştirmen oturumu modu `auto-edit` olsa bile yazamaz.

::: info Onay motoru sınırı
`ask` her araç için gerçek bir gidiş-dönüş işlemidir: motor `ApprovalRequested` olayını journal'a yazar, oturum `awaiting_approval` durumuna geçer ve gönderim yalnızca `ApprovalResolved` sonrasında gerçekleşir. HTTP ve IPC kimlikle çözer. Daemon yeniden başlatması yetim kalmış istekleri kalıcı olarak reddeder. İzin modu ve onay, sandbox'ın yerine geçmez; ikisi de hâlâ uygulanır.
:::

## Shell

`run_command` bilinçli olarak kısıtlanmıştır:

- program **çıplak izin listesindeki bir ad** olmalıdır (`cargo`, `rustc`, `git`, `gh`, `just`, `make`, `pnpm`, `npm`, `ls`, `cat`, `grep`, `rg`, `od`, `wc`, `diff`, …);
- mutlak yollar ve çalışma alanı ikili dosyaları reddedilir;
- doğrudan yorumlayıcılar (`bash`, `sh`, `cmd`, `powershell`, `python`, `node`, `perl`, `ruby`, `php`) ve ağ indiricileri (`curl`, `wget`) varsayılan olarak reddedilir;
- `FCODE_SHELL_ALLOWLIST` listeyi açıkça genişletir (virgülle ayrılmış);
- yıkıcı desenler reddedilir;
- `kill_on_drop` ile sert 180 saniyelik zaman aşımı;
- alt süreç ortamı arındırılır;
- yerel shell komutları `fcode-daemon sandbox-exec` yardımcısı aracılığıyla çalışır:
  - Linux'ta Landlock, yazmaları çalışma alanı ve salt okunur sistem kökleriyle sınırlar;
  - macOS'ta `/usr/bin/sandbox-exec` üzerinden bir Seatbelt SBPL profili, çalışma alanı, `workspace/.fcode-tmp` ve null/terminal aygıtları dışındaki yazmaları reddeder; SSH/bulut kimlik bilgisi dizinleri ile fcode yapılandırma depolarının okunmasını reddeder ve `allow_network` false olduğunda ağı reddeder;
  - Windows'ta çalışma alanı başına bir AppContainer profili, yalnızca çalışma alanı ve kapsamlı geçici dizin için yazma ACL'leri ile isteğe bağlı `internetClient` yeteneği verir, `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` ile başlatır ve kill-on-close Job Object ile sonlandırır. Kendi profil depolamasına ve `ALL APPLICATION PACKAGES` veren konumlara standart AppContainer erişimi sürer; CI kaçış testi verilen çalışma alanı dışındaki olağan kullanıcı geçici konumlarının reddedildiğini doğrular;
  - eksik yardımcılar veya yerel sandbox kurulum hataları komutu sandbox olmadan çalıştırmadan 126 koduyla çıkar;
- `FCODE_DENY_SHELL` güvenli tarafta kalıp reddeder: `0`, `false`, `no`, `off` veya `allow` dışındaki herhangi bir değer shell'i devre dışı bırakır.

Zaten başlamış bir işlem için iptal en iyi çaba iledir. Kesilen bir claim `indeterminate` olarak kapatılır ve asla yeniden yürütülmez; eşzamanlı bir dosya sistemi değişikliği yine de tamamlanmış olabilir. Journal, değişikliğin geri alındığını iddia etmek yerine sonucun bilinmediğini söyler.

::: warning Artık risk
İzin listesindeki derleme araçları (`cargo`, `pnpm`, `git`) proje tarafından tanımlanan derleme betiklerini çalıştırabilir. Landlock, Seatbelt ve AppContainer dosya sistemi ve ağ erişimini sınırlar ancak kodu incelemez. Güvenilmeyen depoları güvenilmeyen girdi olarak ele alın ve düşmanca kod için bir VM veya konteyner kullanın.
:::

## Web araçları

`web_fetch` ve `docs_lookup`, bir SSRF koruması arkasında salt okunur ağ araçlarıdır:

- yalnızca `https://`; gömülü kimlik bilgileri içeren URL'ler reddedilir;
- engellenen host'lar: `localhost`, `metadata*`, `instance-data*`, `*.local`, `*.internal` ve engellenen IP literal'leri (loopback, link-local, özel, IMDS);
- DNS önce çözülür, adresler paylaşılan korumadan geçer ve bağlantı **doğrulanan adrese sabitlenir**, böylece sonraki bir DNS yanıtı isteği yeniden bağlayamaz;
- yönlendirmeler devre dışıdır; bağlantı zaman aşımı 10 sn, genel zaman aşımı 20 sn;
- gövde 1 MiB ile sınırlıdır ve HTML için Markdown'a dönüştürülür;
- `docs_lookup` yalnızca `crates.io`, `docs.rs`, `registry.npmjs.org`, `pypi.org` ve `api.github.com` adreslerine ulaşır; paket adı doğrulamasıyla (GitHub için `owner/repo`).

Salt okunur swarm rolleri `read_file`, `search`, `web_fetch` ve `docs_lookup` çağırabilir: başka hiçbir şeyi değil.

## Salt okunur swarm rolleri

`ReadOnlyRegistry` oturumla anahtarlanır. Planlayıcı, eleştirmen, mimar, kaşif, gözden geçirici ve araştırmacı oturumları salt okunur olarak işaretlenir. Dağıtıcı `read_file`, `search`, `web_fetch` ve `docs_lookup` izin listesini kullanır; diğer her araç modelin görebileceği görünür bir araç hatasıyla reddedilir. Coder ve tester oturumları worktree'leri içinde yazabilir.

## Swarm yalıtımı

- Çalışanlar ayrı git worktree'lerinde çalışabilir.
- Dosya talepleri depoya göre göreli mantıksal yollarla anahtarlanır ve ayırıcılar ile `..` için normalize edilir, böylece aynı bildirilen dosyayı düzenleyen iki worktree çakışır.
- Bir çakışma meydan okuyan çalışanı başarısız yapar ve `ConflictDetected` yayar; otomatik geri alma yoktur.
- Paylaşılan çalışma alanı çalıştırmaları sıralıdır. Yürütmeden sonra keşfedilen bildirilmemiş yollar raporlanır, geri alınmaz; çakışma veriyolu dağıtık bir işlem değil, çalıştırma başınadır.
- Worktree'ler saklanır; fcode kirli worktree'leri asla otomatik birleştirmez veya zorla kaldırmaz.
- Eleştirmen vetosu tüm çalışanları durdurur.

## Ağ

- Sağlayıcı yönlendirmeleri devre dışıdır; TLS rustls kullanır. Yerleşik sağlayıcılar HTTPS gerektirir; özel sağlayıcılar HTTPS veya loopback HTTP'ye izin verir.
- Masaüstü `add_custom_provider` komutu özel, link-local ve metadata IP literal'lerini (loopback dışında) ve metadata benzeri host adlarını reddeder.
- MCP OAuth kaynak meta verileri HTTPS, aynı kaynak olmalıdır ve özel/IMDS adresleri engellenir. Uzak MCP sunucuları ilk bağlantıdan önce aynı kaynak ve özel adres doğrulamasından geçer.
- Daemon HTTP API'si varsayılan olarak yalnızca loopback `Host` değerlerini kabul eder. Kimlik doğrulamalı uzak modda (`FCODE_ALLOW_REMOTE_API=1` ve boş olmayan bir `FCODE_API_TOKEN`) Tailscale adları, LAN IP'leri ve özel ana bilgisayar adları gibi düzgün biçimli loopback dışı `Host` değerlerini de kabul eder. Bozuk Host başlıklarını, açık loopback dışı `Origin` değerlerini ve siteler arası tarayıcı isteklerini reddeder. `FCODE_API_TOKEN` boşluktan ibaret olmayan bir değer taşıyorsa her bağlamada `Authorization: Bearer <token>` gerekir; loopback dışı bağlamalar ayrıca `FCODE_ALLOW_REMOTE_API=1` ister. Daemon izin verici bir CORS başlığı göndermez, böylece bir tarayıcı yanıtları okuyamaz.
- SSRF, dosya sistemi sınırı ve shell politikası hataları hepsi güvenli tarafta kalıp reddeder; DNS doğrulaması istek adresine sabitlenir ve reddedilen bir kanonikleştirme asla çözülmemiş sözcüksel bir yola düşmez.

::: warning Artık risk
Loopback üzerinde HTTP API, `FCODE_API_TOKEN` boşluktan ibaret olmayan bir değer taşımadıkça token gerektirmez. Uzak mod `FCODE_ALLOW_REMOTE_API=1` ve boş olmayan bir `FCODE_API_TOKEN` ister; bearer token, `Sec-Fetch-Site` ve `Origin` denetimlerini yine uygular ve izin verici CORS başlığı göndermez. Tek kullanıcılı bir makinede kullanıcı başına bir daemon çalıştırın ve `8899` portunu bir ağa açmayın.
:::

## Masaüstü sınırı

- Tauri webview sabit bir loopback daemon URL'siyle konuşur; `daemon_get/post/delete` yalnızca `/healthz` ve `/api/v1/...` yollarını kabul eder ve `..`, `://` ve boşluğu reddeder.
- PTY kullanıcı tarafından seçilen bir çalışma alanında sabit bir program kullanır (Windows'ta `powershell.exe`, diğer yerlerde `bash`); çağıranlar bir program yolu enjekte edemez.
- `set_workspace` mevcut bir dizini kanonikleştirir.
- `list_files` sınırlı ve ignore farkındalığına sahip bir yürüyüş kullanır ve `.git`, `target` ve `node_modules` dizinlerini filtreler.
- Tauri özel komutları, yetenek dosyası yalnızca `core:default` verdiğinde bile ayrıcalıklıdır; ön yüz güvenilir koddur ve CSP sıkı kalmalıdır. `img-src` kendine/asset'e, yerel görüntü ekleri için `data:`/`blob:` ve markdown satır içi görüntüleri için `http:`/`https:` ile sınırlıdır; betikler `'unsafe-eval'` olmadan `'self'` ile sınırlı kalır.

::: warning Artık risk
Webview'da bir XSS, terminal dahil özel komutları yönlendirebilir. Ön yüz, tüm model ve depo metnini DOM'a eklemeden önce kaçışlar; arındırılmamış HTML eklemeyin.
:::

## Gizlilik

Telemetri yerel önceliklidir ve isteğe bağlıdır, sonradan geri alınacak bir şey bırakmaz:

- Token kullanımı ve sağlayıcı/model sayaçları yerel bir SQLite deposunda yaşar (`/usage` onu okur); varsayılan bir ağ dışa aktarıcısı yoktur.
- OTLP dışa aktarımı ve istem/çıktı yakalama (`FCODE_OTEL_PROMPT_CAPTURE`) iki ayrı anahtardır, ikisi de varsayılan olarak kapalıdır ve ayarladığınız yerde görünürdür.
- Yapılandırılmış her sağlayıcı anahtarı loglardan, span'lerden, journal alıntılarından ve saklanan telemetriden arındırılır.

## Journal ve IPC

- Journal başına bir yazıcı kilidi, sembolik bağlantı takma adları dahil.
- IPC çerçeveleri 4 MiB ile sınırlıdır.
- Unix soketi `0600` moduyla oluşturulur; kaldırmadan önce soket türü ve dev/ino denetlenir.
- Windows adlandırılmış kanalları v1.x'te varsayılan kullanıcı güvenlik tanımlayıcısına güvenir; özel bir ACL [yol haritasında](https://github.com/ftooling/fcode/blob/main/docs/ROADMAP.md) listelenir.
- Bir çökme yetim kalmış bir araç yan etkisini asla yeniden yürütmez; claim başarısız olarak kapatılır.

## Güvenlik açığı bildirme

Bkz. [`SECURITY.md`](https://github.com/ftooling/fcode/blob/main/SECURITY.md).
Genel bir issue açmayın: GitHub Private Vulnerability Reporting kullanın.

## v1.0.6 sınırları

- Dikey paket manifestleri renkleri, göreli istem dosyalarını (dizin dolaşma ve sembolik bağlantılar reddedilir), yetenek gereksinimlerini ve içerik sınırlarını doğrular. Bildirimsel paneller, kaçışlı host işlemeden önce doğrulanan salt veri JSON'dur.
- Kanonik depo değişikliği kilitleri, dosya yazma/düzenleme/silmelerini ve değişiklik yapan git komutlarını sınırlı bekleme ve yapılandırılmış `workspace_lock_busy` hatalarıyla sıraya sokar; advisory dosya kilitleri SIGKILL'de serbest bırakılır.
- Windows MCP ve eklenti alt süreçleri bir `KILL_ON_JOB_CLOSE` Job Object içinde çalışır.
- Oturum notları kontrol dizilerini çıkarır ve veritabanı ile açık dışa aktarımlarla sınırlıdır. Ayrık turlar mevcut onay, sandbox ve write-ahead claim garantilerini korur.
