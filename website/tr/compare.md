---
description: "fcode v1.1.0'un OpenCode, Claude Code, Codex CLI, Zed Agent ve Goose ile mimari ve iş akışı karşılaştırması ve dürüst ödünleşimler."
tagline: "fcode v1.1.0'ın OpenCode, Claude Code, Codex CLI, Zed Agent ve Goose ile karşılaştırması."
---

# Karşılaştırma

fcode v1.1.0 itibarıyla bu sayfa, fcode'un nasıl kurulduğunu ve bir iş akışına
nasıl oturduğunu OpenCode, Claude Code, Codex CLI, Zed Agent ve Goose ile
karşılaştırır. Yol haritası vaatlerini değil, depo belgelerindeki yayımlanmış
davranışı anlatır. Rakiplerle ilgili sütunlar [Kıyaslamalar](/tr/benchmarks)
sayfasında 2026-12-23 tarihinde üst kaynak belgelerine karşı denetlenen mimari
tabloyu izler; üst kaynak ürünler sık sık değişir, bu yüzden bir araca bağlı
kalmadan önce güncel ayrıntıları satıcısıyla doğrulayın.

Ölçülen açılış ve RSS sayıları burada tekrarlanmaz. Eşleştirilmiş aynı
çalıştırıcı ölçümleri, ortam, yöntem ve uyarılar
[Kıyaslamalar](/tr/benchmarks) sayfasındadır. Yayımlanan güncel çalıştırma
v1.0.6 üzerinde kaydedildi ve henüz v1.1.0 için bir kıyaslama çalıştırması
kaydedilmedi.

## Bir bakışta mimari

| Araç | Çalışma zamanı ve yüzeyler | Sağlayıcılar | Düzenleme güvenliği | Çoklu ajan | Protokoller ve uzantılar |
|---|---|---|---|---|---|
| **fcode** | Tek yerel Rust çalışma alanı; CLI, Ratatui TUI, Tauri v2 Masaüstü | 330+ katalog (`/connect`), yerel loopback yoklamaları, Vertex AI ADC, açık model izin listesi | `LINE#HASH` atomik çapaları ve kontrol noktaları; `/undo` | Planlayıcı, eleştirmen, worktree'ler ve dosya kilitleriyle yerleşik `/swarm` orkestratörü | CoALA SQLite/FTS5/vektör belleği; MCP istemci ve sunucu; ACP v1 ve v2; Cordis eklenti kapsayıcısı; dikey paketler v2 |
| **OpenCode** | Rust masaüstü istemcili TypeScript (Bun); TUI, Masaüstü, CLI, IDE/ACP | `models.dev` kataloğu (`/connect`), yerel Ollama, LM Studio, vLLM, Vertex AI ADC | Fark incelemeli dosya okuma/düzenleme | Build ve plan ajanları ile alt ajanlar | `AGENTS.md`, LSP, MCP, ACP v1 |
| **Claude Code** | npm ile kurulan, Node çalışma zamanı gerektirmeyen yerel ikili dosya; CLI, IDE uzantıları, Masaüstü uygulaması | Anthropic, Bedrock, ADC üzerinden Vertex AI, Foundry | Geri sarma kontrol noktalarıyla dize değiştirme | Alt ajanlar ve Agent Teams | `CLAUDE.md`, MCP, Agent SDK; harici adaptörle ACP |
| **Codex CLI** | npm sarmalayıcılı Rust yerel ikili dosyası; CLI, Masaüstü uygulaması, IDE uzantısı | OpenAI, ADC üzerinden Vertex AI, Bedrock, özel Responses sağlayıcıları, yerel Ollama ve LM Studio | Yama uygulama, git diff ve sandbox | Alt ajanlar ile bulut ve yerel thread'ler | `AGENTS.md`, MCP; harici adaptörle ACP |
| **Zed Agent** | Yerel Rust düzenleyici; Zed IDE'ye yerleşik | Zed, kendi anahtarını getir ve yerel sağlayıcılar | İncelemeli düzenleyici tampon düzenlemeleri | Düzenleyicide ajan thread'leri | Zed bağlamı, ACP, MCP |
| **Goose** | Electron masaüstü uygulamalı Rust çekirdeği; CLI, Masaüstü, ACP sunucusu | Vertex AI, yerel Ollama ve süreç içi yerel modeller dahil 85+ sağlayıcı | Onay modları ve araç izinleri | Alt ajanlar ve tarifler | `.goosehints`, MCP-native entegrasyon, ACP |

## fcode'un izlediği farklı yol

### Tek yerel daemon ve paylaşılan journal

fcode, CLI, Ratatui TUI, Tauri v2 masaüstü uygulaması ve MCP sunucusunun arkasında
tek bir loopback daemon ve tek bir SQLite journal tutar. Terminalde başlatılan
bir oturum masaüstü uygulamasında sürdürülebilir; istemci bağlantısı koptuğunda
daemon içindeki ayrık turlar çalışmaya devam eder ve yeniden bağlanınca journal
ile SSE yeniden oynatılır. Daemon katı host ve origin kontrolleriyle loopback
üzerinde dinler; loopback dışı bağlar hem `FCODE_ALLOW_REMOTE_API=1` hem de boş
olmayan bir `FCODE_API_TOKEN` gerektirir. Bu, makineler arası journal eşitlemesi
ve barındırılan ekip kontrol düzlemi olmayan yerel öncelikli bir tasarımdır.

### Güvenli tarafta kalan kapılar ve işletim sistemi sandbox'ı

fcode; model çıktısını, sağlayıcı yanıtlarını, depo içeriğini, MCP araç
şemalarını, getirilen web sayfalarını, eklenti manifestlerini ve doğal dil
otomasyon planlarını güvenilmez sayar. Model yolları, komutları veya modelleri
serbestçe seçmez: her yan etki, güvenli tarafta kalan (fail-closed) bir daemon
kapısından geçer.

- Yol politikası hedefleri kanonikleştirir, dizin kaçışlarını ve sembolik bağlantı
  kaçışlarını reddeder ve kimlik bilgisi depoları, anahtar malzemesi, `.env*`,
  `.git` ile `.fcode` için yerleşik katı retleri uygular. Yerleşik politika
  `.env.example`, `.env.sample` ve `.env.template` şablonlarına açıkça izin
  verirken gerçek `.env*` gizli dosyaları engellenmiş kalır. Bir depo sınırı
  `.fcode/policy.toml` yazma izin listeleri ve katı ret kurallarıyla
  daraltabilir, ancak genişletemez.
- Kabuk komutları çıplak izin listesindeki adlardan olmalı, temizlenmiş bir
  ortamla ve 180 saniyelik zaman aşımıyla çalışmalı ve işletim sistemi
  sandbox'ından geçmelidir: Linux'ta Landlock, macOS'ta Seatbelt ve Windows'ta
  AppContainer. Yardımcı araç eksikse ya da sandbox kurulumu başarısız olursa
  komut sandbox olmadan çalışmak yerine 126 ile çıkar.
- Web getirme araçları HTTPS ister; özel, loopback, link-local ve metadata
  host'larını engeller, DNS yanıtlarını doğrulanan adrese sabitler ve MCP
  getirme yolunda yönlendirmeleri reddeder. Uzak MCP uç noktaları aynı
  doğrulamadan geçer, çerçeveler ve gövdeler sınırlandırılır ve güvenilmez stdio
  sunucuları `approval-required` oturumlarında başlatılmadan önce reddedilir.
- Her sağlayıcının her istekten önce yeniden denetlenen açık bir model listesi
  vardır ve başka bir rotaya sessiz yedekleme yoktur: rota değişikliği görünür
  bir olay ya da hatadır.

[Güvenlik Modeli](./security.md) sınırları ve artık riskleri tümüyle listeler.
Uzak WSL ve SSH oturumlarında henüz işletim sistemi sandbox'ı yoktur, Linux
Landlock ağ kuralları yalnızca TCP'yi kapsar ve izin listesindeki derleme
araçları projenin tanımladığı derleme betiklerini yine çalıştırabilir; bu yüzden
güvenilmez depolar yine de bir VM veya kapsayıcı içinde çalıştırılmalıdır.

### Çapalı düzenlemeler, incelenebilir worktree'ler ve yerleşik swarm

fcode'un düzenleme yolu `LINE#HASH` çapalarını kullanır: başvurulan satır
okunduğundan beri değiştiyse düzenleme reddedilir ve `/undo` önceki durumu geri
getirir. Tek oturumluk `fcode --worktree` çalıştırması yönetilen bir git
worktree'sinde çalışır, farkı incelemeye açar ve tam olarak incelenen baytları
yalnızca incelenen özet (digest) değerine bağlı açık onaydan sonra uygular.

Paralel iş için `/swarm` bir plan kurar, bir eleştirmenin planı
sorgulamasına izin verir ve ardından işi depoya göreli dosya talepleriyle
çalışanlar arasında böler. Çalışanlar ayrı git worktree'leri kullanabilir;
çakışan talepler karşı çıkan çalışanı başarısız kılar ve sessizce birleştirmek
yerine görünür bir olay yayar. Worktree'ler korunur, asla otomatik birleştirilmez
ve kirli worktree'ler zorla kaldırılmaz.

### MCP, ACP, eklentiler ve dikey paketler

fcode, MCP'yi hem istemci hem sunucu olarak konuşur. Stdio MCP sunucusu SHA-256
ile kilitlenmiş araç şemalarını kullanır; harici istemci sunucu başına zaman
aşımları ve çıktı sınırlarıyla stdio, Streamable HTTP ve HTTP+SSE destekler.
ACP v1 ve v2 stdio üzerinden uygulanır; `fcode acp --setup` ile terminal
oturum açma kurulumu, yapılandırılmış araç çağrısı ve kullanım güncellemeleri ve
akan metin için journal uzlaştırması buna dahildir.

Eklentiler, yetenek manifestli Cordis bağımlılık enjeksiyonu kapsayıcısında
çalışır: bildirilmemiş veya verilmemiş yetenekler güvenli tarafta kalıp
reddedilir, ara katmanlar yalnızca bir kararı sıkılaştırabilir ve kurulu
eklentiler siz `fcode plugins enable <id>` komutunu çalıştırana kadar kapalı
kalır. Dikey paketler v2; doğrulanmış modlar, istemler ve host tarafından
kaçışlı metin olarak çizilen bildirimsel JSON panelleri ekler; hiçbir eklenti
HTML, CSS veya JavaScript'i çalıştırılmaz.

Harness köprüleri, sınırlı bir görevi başka bir düzeneğe devretmek için isteğe
bağlı bir MCP devir sözleşmesidir. fcode, köprü manifestindeki `workspace_scope`
ve yetenekleri kurulum sırasında doğrular ve standart bir stdio MCP sunucu
girdisi saklar; araç çağrıları araç adını ve JSON bağımsız değişkenlerini
iletir, çalışma zamanı uygulaması ise köprü sürecine aittir. Üç eşlik eden
köprü deposu (`agy-bridge`, `codex-bridge` ve `claude-bridge`) planlanmıştır ve
v1.1.0'da pakete dahil
değildir; manifest ve kurulum yolu vardır ve altı yerel MCP ön ayarı bugün
çalışır. Bkz. [Harness Köprüleri](./harness-bridges.md) ve
[Uzantılar](./extensions.md).

## Dürüst ödünleşimler

- **Yaş ve ekosistem.** fcode'un ilk genel sürümü 2026-12-18'de v1.0.0 oldu ve
  v1.1.0 2026-12-30'da geldi. Buradaki diğer araçlardan daha yenidir; bu yüzden
  daha küçük bir üçüncü taraf ekosistemi ve daha az uzun ömürlü entegrasyon
  bekleyin.
- **Lisans.** fcode, AGPL-3.0-or-later ile lisanslanmıştır. Kuruluşunuz copyleft
  lisansı benimseyemiyorsa bu karşılaştırmadaki başka bir araç daha uygun
  olabilir.
- **Bakım.** ftooling, Furkan Köykıran tarafından tek başına ve birkaç dış
  katkıda bulunanla sürdürülür. fcode'un arkasında büyük bir satıcı destek
  kuruluşu yoktur.
- **Yerel öncelikli kapsam.** fcode, bulut tarafından yönetilen bir ekip SaaS
  kontrol düzlemi yerine yerel öncelikli bir daemon, işletim sistemi
  sandbox'ı ve dikey paketlere odaklanır. Makineler arası journal eşitlemesi ve
  barındırılan bir ekip panosu yoktur. Codex CLI karşılaştırma tablosunda bulut
  ve yerel thread'leri listeler; ekibiniz barındırılan bir hizmet veya yönetilen
  satın alma süreci gerektiriyorsa her satıcının güncel teklifini doğrulayın.
- **Platform sınırları.** Uzak WSL ve SSH oturumlarında henüz işletim sistemi
  sandbox'ı yoktur, Linux Landlock ağ kuralları yalnızca TCP'yi kapsar ve
  SignPath üretim Authenticode imzalaması HSM sürüm sertifikasını beklerken
  fcode sürüm dosyaları şu anda imzasızdır. Bkz. [Güvenlik Modeli](./security.md).
- **Devir köprüleri.** Eşlik eden harness köprü depoları v1.1.0'da pakete dahil
  değil, planlanmıştır. İncelenmiş bir üçüncü taraf manifestini bugün
  kurabilirsiniz, ancak fcode tarafından paketlenen hazır bir köprü yoktur.

## İş akışına uyum

- **fcode'u seçin** yerel bir daemon, terminal ve masaüstü arasında tek oturum,
  güvenli tarafta kalan işletim sistemi sandbox'ı, hash çapalı düzenlemeler ve
  dikey çalışma tezgahı paketleri isteyenler için.
- **OpenCode'u seçin** TUI, masaüstü, CLI ve IDE/ACP yüzeyleriyle TypeScript ve
  Bun yığını ve `models.dev` kataloğu isteyenler için.
- **Claude Code'u seçin** zaten Anthropic modellerinde ya da Bedrock, Vertex AI
  veya Foundry üzerindeyseniz ve alt ajanlar ile Agent Teams istiyorsanız.
- **Codex CLI'yı seçin** zaten OpenAI üzerindeyseniz ya da bulut ve yerel
  thread'lerle yama, git diff ve sandbox akışını istiyorsanız.
- **Zed Agent'ı seçin** ajanı Zed düzenleyicisi içinde, düzenleyici tampon
  incelemesi ve ACP ile istiyorsanız.
- **Goose'u seçin** tarifler ve onay modlarıyla MCP-native bir CLI ve masaüstü
  istiyorsanız.

İlgili sayfalar: [Başlangıç](./getting-started.md),
[Güvenlik Modeli](./security.md), [Açık Standartlar](./standards.md) ve
[Kıyaslamalar](/tr/benchmarks).
