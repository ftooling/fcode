---
description: "fcode'un büyük görevleri planlayıcı, denetçi ve paralel çalışanlara nasıl böldüğünü okuyun. Kilitler bildirilen yolları korur, diğer çakışmalar raporlanır."
tagline: "/swarm büyük görevleri bir denetçiyle birlikte paralel çalışanlara nasıl böler?"
---

# Swarm Orkestrasyonu

Durum: v1.0.10. Tek bir ajan döngüsü tek bir iş parçacığını iyi yönetir. Daha büyük görevler ayrıştırma, bağımsız bir eleştirmen ve paralel keşif gerektirir; fcode bunları yerleşik `/swarm` olarak sunar: istem hileleri değil, birinci sınıf motor oturumları.

Her çalışanın journal'a kaydedilmiş kendi oturumu vardır, her araç çağrısı motorun write-ahead claim ve kurtarma semantiğini korur ve her yaşam döngüsü olayı kalıcıdır ve TUI ile masaüstü tarafından yeniden oynatılabilir.

## Yaşam döngüsü

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/swarm-lifecycle-dark-tr-phone.svg" width="360" height="813" />
    <img src="/diagrams/swarm-lifecycle-dark-tr.svg" width="720" height="446" alt="Swarm koşusu yaşam döngüsü diyagramı: RunStarted, PlanProposed, CriticReviewed, görev başına çalışanlar ve RunCompleted; veto veya geçersiz JSON koşuyu sıfır çalışanla başarısız yapar, critic_fallback ayarlı değilse eleştirmen sağlayıcı hatası RouteChanged olmadan koşuyu bitirir ve açık bir yedek RouteChanged yayıp eleştirmeni yeniden çalıştırır, bildirilen yollar her çalışandan önce kilitlenir." loading="lazy" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/swarm-lifecycle-light-tr-phone.svg" width="360" height="813" />
    <img src="/diagrams/swarm-lifecycle-light-tr.svg" width="720" height="446" alt="Açık temada swarm koşusu yaşam döngüsü diyagramı: RunStarted, PlanProposed, CriticReviewed, görev başına çalışanlar ve RunCompleted; veto veya geçersiz JSON koşuyu sıfır çalışanla başarısız yapar, critic_fallback ayarlı değilse eleştirmen sağlayıcı hatası RouteChanged olmadan koşuyu bitirir ve açık bir yedek RouteChanged yayıp eleştirmeni yeniden çalıştırır, bildirilen yollar her çalışandan önce kilitlenir." loading="lazy" decoding="async" />
  </picture>
  <figcaption>Çalışanlar yalnızca eleştirmen onayından sonra başlar. Her çalışanın journal'a kayıtlı bir oturumu, etkinse bir worktree'si ve yol kilitleri vardır.</figcaption>
</figure>

Bozuk bir plan `InvalidPlan` ile başarısız olur; eleştirmen vetosu `Rejected` ile başarısız olur. Her ikisi de terminal ve görünürdür ve hiçbir çalışanı çalışır durumda bırakmaz.

## Plan sözleşmesi

Planlayıcı bir JSON dizisi döndürmelidir:

```json
[
  {
    "role": "coder",
    "task": "Implement the endpoint",
    "write_paths": ["crates/api/src/health.rs"]
  },
  {
    "role": "tester",
    "task": "Run and report the verification",
    "write_paths": []
  }
]
```

Orkestratör tarafından uygulanan kurallar:

- en fazla `max_tasks` görev (varsayılan 8);
- görev başına boş olmayan bir hedef;
- rol `architect`, `coder`, `scout`, `reviewer`, `tester` veya `researcher` olarak ayrıştırılmalıdır (`planner`, `critic` ve `orchestrator` ayrılmıştır);
- plan, eleştirmenin `{"verdict":"approve"` onayı olmadan kabul edilmez.

Plan istemi ayrık yazma yolları ister. Dosya kilidi veriyolu çalışma zamanındaki zorlayıcı mekanizmadır; eleştirmen statik planı inceler.

## Eleştirmen sözleşmesi

Eleştirmen şunu döndürmelidir:

```json
{ "verdict": "approve", "notes": "why the plan is safe and verifiable" }
```

Yalnızca birebir `approve` (büyük/küçük harf duyarsız) geçer. Eksik veya geçersiz JSON, `revise` kararı ya da eleştirmen oturumu hatası, açık bir yedek yapılandırılmadığı sürece çalıştırmayı veto eder.

### Yedek

`SwarmConfig.critic_fallback` isteğe bağlı bir yedek eleştirmen rotası adlandırır (varsayılan `None`). Birincil eleştirmen başarısız olduğunda ve yedek yapılandırılmadığında koşu `RouteChanged` olayı olmadan orada biter. Bir yedek yapılandırıldığında orkestratör:

1. `RouteChanged { from, to, reason }` olayını yayar;
2. eleştirmeni yedek rota üzerinde yeniden çalıştırır;
3. yalnızca o eleştirmen onaylarsa devam eder.

Sessiz bir model takası yoktur: her yedek journal'a kaydedilir ve denetlenebilirdir. Aileler arası bir eleştirmeni açıkça yapılandırın; örneğin birincil olarak `anthropic/claude-sonnet-4-5` ve yedek olarak `openai/gpt-5.2`.

## Dinamik yetenek tabanlı otomatik yönlendirme

Swarm yönlendiricisi çalışan yeteneklerini bildirir ve her görevi yapabilecek bir model/worktree birleşimine atar:

1. **Yetenek bildirimi**: her çalışan başlatma anında yeteneklerini (read, write, edit, shell, image) bildirir.
2. **Model yetenek haritası**: yönlendirici rotaları yetenek profillerine eşler (ör. `openai/gpt-5.2` → `{read, write, tools}`).
3. **Kademeli seçici**: bir görev bir yetenek gerektirdiğinde yönlendirici önce birincil rotayı dener; hız sınırı, `ModelNotAllowed` veya zaman aşımında yapılandırılmış yedek listesini gezer, örneğin `openai/gpt-5.2` → `anthropic/claude-sonnet-4-5` → `ollama/qwen2.5-coder:7b`. Her atlama görünür bir `RouteChanged` olayı yayar.
4. **Worktree yalıtımı**: her çalışan yalıtılmış bir git worktree alır; dosya kilidi veriyolu bildirilen yollarda çakışmaları önler.
5. **Efor seçici**: planlayıcı bir efor seviyesi (low, medium, high, max, ultra) talep edebilir; yönlendirici bunu bir model varyantına eşler (ör. `#high`).

## Eleştirmen/worktree'ler/dosya kilidi veriyolu

- **Worktree yalıtımı**: `GitWorktrees`, `fcode-tools` içindeki `WorktreeManager` yapısını sarar:
  - depoyu `gix` ile keşfeder;
  - `HEAD` üzerinde `fcode/<run>-<role>-<index>` dalını oluşturur;
  - her çalışana `AgentSpawned` içinde yayımlanan kanonik bir worktree yolu verir;
  - asla otomatik birleştirme yapmaz ve bir worktree'yi asla zorla kaldırmaz.
- Worktree'ler `<repo-parent>/.fcode-worktrees/` altında yaşar. Bir çalışanın araçları daemon dağıtıcısı tarafından o worktree köküne bağlanır ve sonuçlar insan incelemesi için saklanır: temizlik açık bir `git worktree remove` kararıdır.
- **Dosya kilidi çakışma veriyolu**: Kilitler depoya göre göreli mantıksal yollarla anahtarlanır ve `/`, `.` ve `..` için normalize edilir. Farklı worktree'lerde `src/lib.rs` düzenleyen iki çalışan yine de çakışmalıdır.

Çakışma durumunda:
- `ConflictDetected { path, holder, challenger }` yayılır;
- meydan okuyan çalışan başarısız olur ve çıktısı özete kabul edilmez;
- otomatik geri alma denenmez.

Garanti, yalıtılmış worktree'lerdeki **bildirilen yazma yolları** için en güçlüdür: çalışanlar çalıştırmadan önce bildirilen yolları sahiplenir. Yalnızca bir çalışan çalıştıktan sonra keşfedilen yollar sonradan raporlanır: zaten gerçekleşmiş bir yazmayı geri alamazlar. Bu nedenle paylaşılan çalışma alanı çalıştırmaları sıralı olmaya zorlanır ve bağımsız eşzamanlı çalıştırmalar tek bir genel kilit kayıt defterini paylaşmaz. Veriyolunu dağıtık bir işlem değil, çalıştırma başına önleme ve raporlama olarak değerlendirin.

<figure class="shot">
  <img src="/demo/fcode-desktop-mission-panel-dark.webp" width="454" height="654" alt="fcode masaüstü Görev Kontrolü paneli, bir /swarm koşusunun ajanlarını, çalışan işçilerini, dosya kilidi rozetlerini ve ajan mesaj günlüğünü gösteriyor." loading="lazy" decoding="async" />
  <figcaption>Yerel bir /swarm koşusunu ajanları, dosya kilitleri ve mesajlarıyla gösteren Görev Kontrolü.</figcaption>
</figure>

## Eşzamanlılık

- `max_parallel`, HTTP API tarafından `1..=4` aralığına sıkıştırılır (varsayılan 2).
- Worktree'ler olmadan etkin çalışan eşzamanlılığı 1'e zorlanır.
- Bir Tokio semaforu çalışan yürütmesini kapılar; sağlayıcı yöneticileri dış hız sınırı olarak kalır, böylece swarm eşzamanlılığı onları asla atlamaz.
- `max_tasks` plan boyutunu sınırlar; ajan adım bütçesi (varsayılan 64, aralık 4..512) her çalışanın iç araç döngüsünü sınırlar.

| Durum | Önerilen `max_parallel` |
|---|---|
| Tek makinede ücretsiz katman sağlayıcıları | 1-2 |
| Bağımsız salt okunur araştırma | 2 |
| Tek depoda birden çok yazma çalışanı | 1-2 (worktree'ler onları yalıtır) |
| `--no-worktrees` paylaşılan çalışma alanı | 1 (paralel yazmalar sıralı olmaya zorlanır) |

## Çalıştırma başlatma

```bash
# CLI
fcode swarm --cwd ~/repo --parallel 2 "Add a health-check endpoint and verify it"

# TUI
/swarm Add a health-check endpoint and verify it

# HTTP API
curl -X POST http://127.0.0.1:8899/api/v1/swarms \
  -H 'content-type: application/json' \
  -d '{"goal":"Add a health-check endpoint","cwd":"/home/user/repo","max_parallel":2}'
```

Masaüstünün **▲ Swarm** düğmesi aynı isteği `max_parallel: 2` ile gönderir ve Mission denetçisini açar.

## Çalıştırmayı izleme

| Uç nokta | Davranış |
|---|---|
| `GET /api/v1/swarms/{id}` | tam yeniden oynatma görünümü |
| `GET /api/v1/swarms/{id}/events?after_seq=N` | sınırlı yoklama |
| `GET /api/v1/swarms/{id}/stream` | SSE yeniden oynatma + canlı, `seq` ile tekilleştirilmiş |

Olay havuzu, çalıştırma başına sınırlı 2048 olaylık yeniden oynatma geçmişi tutar. TUI ve masaüstü indirgeyicileri ajan ağacını, çakışmaları, planı ve eleştirmen durumunu bu olaylardan yeniden oluşturur. `fcode swarm` aynı olayları insan özeti olarak yazdırır; çakışmalar (`!! conflict on <path>`) ve ajan başına sonuçlar dahil.

## Bilinen sınırlar

- Çalışan worktree'lerinden otomatik birleştirme yok ve PR oluşturma yok. fcode yalıtılmış sonuçları inceleme için saklar; kirli bir worktree'yi asla zorla birleştirmez veya silmez.
- Planlayıcı ve eleştirmen salt okunur oturumlardır. Bir model bunu yok sayıp bir yazma aracı çağırırsa dağıtıcı bunu, modelin görebileceği görünür bir araç hatasıyla reddeder.
- Eleştirmen yedeği farklı bir rotadır, mutlaka farklı bir model ailesi değildir.
- Çakışma veriyolu süreç içidir ve çalıştırma başınadır; journal başına bir daemon.

İlgili rotalar için bkz. [Sağlayıcılar ve Modeller](./providers.md).
