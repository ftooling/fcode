---
description: "İsteğe bağlı köprülerin küçük ve sınırlı bir görevi başka bir kodlama ajanına nasıl devrettiğini; dosya, günlük ve onay denetiminin fcode'da kaldığını öğrenin."
tagline: "İsteğe bağlı köprüler, küçük bir görevi başka bir kodlama ajanına güvenle devreder."
---

# Düzenek Köprüleri

fcode, başka bir ajanın etrafındaki bir sarmalayıcı değil, yerel bir düzenektir. Bir **düzenek köprüsü**, fcode çalışma alanı kapsamını, journal'ı ve onay sınırını korurken sınırlı bir görevi başka bir kodlama düzeneğine devreden isteğe bağlı bir MCP sunucusudur.

## Durum

Köprü manifest sözleşmesi ve kurulum yolu v1.0.10 içinde çalışır durumdadır. Üç eşlik eden köprü deposu planlanmıştır ve pakete dahil değildir; `fcode mcp bridges` güncel durumu yazdırır:

| Köprü | Düzenek | Durum |
|---|---|---|
| `agy-bridge` | Antigravity | planlandı |
| `codex-bridge` | Codex | planlandı |
| `claude-bridge` | Claude Code | planlandı |

Köprüler, fcode journal'ına ve onay iletimine uyan stdio tabanlı MCP sunucularıdır. Hiçbir köprü ikili dosyası uydurulmaz veya örtük olarak indirilmez: yerel olarak hazırlanmalı veya `fcode mcp install --manifest` ile kurulmalıdır.

## Yerel ön ayarlar (şimdi kullanılabilir)

Bunlar fcode içinde kimlik bilgisi gerektirmeyen, çalışma alanı kapsamlı MCP sunucularıdır:

| Ön ayar | Araçlar | Sınır |
|---|---|---|
| `fcode-filesystem` | çapalı okuma, düzenleme, arama, politika | çalışma alanı kökü, şema kilidi |
| `fcode-git` | git status, git diff, yönetilen worktree'ler | sabit git argv, shell yok |
| `fcode-memory` | `.fcode/memory.jsonl` yaz/ara | çalışma alanı yereli |
| `fcode-web` | korumalı HTTPS getirme | yalnızca genel adresler, yönlendirme yok |
| `fcode-diagnostics` | çalışma alanı/araç zinciri yoklamaları | salt okunur, derleme yok |
| `fcode-docs` | gömülü belge araması | yalnızca paketlenmiş belgeler |

Birini doğrudan çalıştırın:

```bash
fcode-mcp --preset fcode-git --root .
fcode mcp --preset fcode-filesystem
```

Birini daemon MCP kayıt defterine kurun:

```bash
fcode mcp install fcode-filesystem
```

## Köprü manifesti

```json
{
  "schema_version": 1,
  "name": "agy-bridge",
  "version": "0.1.0",
  "protocol": "fcode-harness-bridge/1",
  "status": "installed",
  "transport": { "kind": "stdio", "command": "agy-bridge", "args": ["mcp"] },
  "capabilities": [
    "task_delegation",
    "streaming_progress",
    "workspace_scope",
    "approval_forwarding"
  ]
}
```

Doğrulama kuralları:

- kebab-case ad, sınırlı sürüm;
- birebir protokol dizesi;
- shell meta karakteri içermeyen stdio komutu ve NUL içermeyen argv;
- `workspace_scope` zorunlu;
- yinelenen yetenek yok.

Manifesti inceledikten sonra kurun:

```bash
fcode mcp install --manifest ./agy-bridge.json
```

## Delegasyon sözleşmesi

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/bridge-delegation-dark-tr-phone.svg" width="360" height="640" />
    <img src="/diagrams/bridge-delegation-dark-tr.svg" width="720" height="330" alt="Akış diyagramı: fcode sınırlı bir görevi stdio MCP üzerinden düzenek köprüsüne gönderir, köprü bunu harici bir kodlama düzeneğine devreder, sonuç geri döner ve değişiklik yapan eylemler fcode journal'ında onay bekler." loading="lazy" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/bridge-delegation-light-tr-phone.svg" width="360" height="640" />
    <img src="/diagrams/bridge-delegation-light-tr.svg" width="720" height="330" alt="Açık temada akış diyagramı: fcode sınırlı bir görevi stdio MCP üzerinden düzenek köprüsüne gönderir, köprü bunu harici bir kodlama düzeneğine devreder, sonuç geri döner ve değişiklik yapan eylemler fcode journal'ında onay bekler." loading="lazy" decoding="async" />
  </picture>
  <figcaption>Journal ve onay sınırı fcode'da kalır; köprü yalnızca görevi ve ilerlemeyi iletir.</figcaption>
</figure>

1. fcode kanonik çalışma alanı, model rotası, istem ve sınırlı bağlamla bir görev gönderir.
2. Köprü, bir fcode tur kimliğiyle ilerleme bildirimleri akıtır.
3. Değişiklik yapan bir eylem bir fcode onay isteği olarak iletilir. Köprü bunu otomatik onaylayamaz; yalnızca fcode motoru `ApprovalResolved` olayını journal'a yazdıktan sonra sürer.
4. Son sonuç sınırlı bir metin/artifact özetidir. Ne çalıştığına dair doğruluk kaynağı fcode journal'ı olarak kalır.
5. Köprü çökmesi bir araç hatasıdır; fcode turu başarısız olarak işaretler ve sonucu belirsiz bir yan etkiyi asla yeniden yürütmez.

Karar kaydı için bkz. [ADR-0005](https://github.com/ftooling/fcode/blob/main/docs/adr/0005-harness-bridge-mcp-architecture.md).
