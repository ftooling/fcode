---
description: "Bir model sağlayıcısı bağlayın, anahtarını saklayın ve fcode'un hangi modelleri kullanabileceğini seçin. Her rota açıktır, sessiz yedek yoktur."
tagline: "Model sağlayıcılarını bağlayın, anahtarları yönetin ve açık model listeleri belirleyin."
---

# Sağlayıcılar ve Modeller

Durum: v1.2.0. fcode'da model yönlendirme açık kalır ve iki kural her yerde geçerlidir:

1. **Açık model listeleri**: her sağlayıcı kendi model kimliği listesini taşır. Listede olmayan bir rota, herhangi bir HTTP isteği oluşturulmadan önce `ModelNotAllowed` hatasıyla başarısız olur.
2. **Gizli yedek yok**: bir rota değişikliği ya açık bir `RouteChanged` olayıdır ya da kullanıcının görebileceği bir hatadır.

İlk başlatma yapılandırma gerektirmez: ön ayarlar ortam kimlik bilgilerinden kaydolur, loopback çıkarım sunucuları otomatik olarak yoklanır ve `/connect` geri kalan her şeyi kapsar.

## `/connect` kataloğu

`/connect`, TUI'de 330 bilinen sağlayıcının aranabilir kataloğunu açar: barındırılan API'ler, ağ geçitleri ve yerel çıkarım sunucuları. Aynı katalog, Masaüstü sağlayıcı sihirbazını (`/providers` veya **Connect Provider**) destekler. Her girdi temel URL'yi, beş wire protokolünden birini (`openai_chat`, `openai_responses`, `anthropic_messages`, `gemini_native`, `vertex`) ve kimlik bilgisi ortam değişkeninin adını sağlar. Bir girdi seçmek, düzenlenebilir bir model listesiyle `providers.toml` kaydı yazar; bir kimlik bilgisi mevcut olana kadar (veya sunucu loopback olana kadar) hiçbir şey kaydolmaz. CLI aynı kataloğu `fcode providers search <query>` ve `fcode providers connect <id>` komutlarıyla gezer.

<figure class="shot">
  <img src="/demo/fcode-desktop-provider-wizard-dark.webp" width="846" height="912" alt="Connect a provider başlıklı fcode masaüstü sağlayıcı sihirbazı: beş girdili yerel sunucular grubu ve Ollama, Anthropic, OpenAI, Google Gemini, OpenRouter ile Amazon Bedrock dahil on iki sağlayıcılı popüler katalog; Amazon Bedrock, wire lehçesi yerel Rust ile uygulanmadığı için Kullanılamaz notuyla işaretli." loading="lazy" decoding="async" />
  <figcaption>Masaüstü sağlayıcı sihirbazı, TUI'deki aynı /connect kataloğunu yerel sunucular ve popüler sağlayıcılar olarak ikiye ayırır.</figcaption>
</figure>

<ProviderCatalog locale="tr" />

## Yaygın rotalar

| Sağlayıcı | Rota örneği | Kimlik bilgisi |
|---|---|---|
| OpenAI | `openai/gpt-5.2` | `OPENAI_API_KEY` |
| Anthropic | `anthropic/claude-sonnet-4-5` | `ANTHROPIC_API_KEY` |
| Google Gemini | `gemini/gemini-2.5-pro` | `GEMINI_API_KEY` |
| OpenRouter | `openrouter/<vendor>/<model>` | `OPENROUTER_API_KEY` |
| DeepSeek | `deepseek/deepseek-chat` | `DEEPSEEK_API_KEY` |
| Groq | `groq/<model>` | `GROQ_API_KEY` |
| Ollama | `ollama/qwen2.5-coder:7b` | yok (loopback) |
| LM Studio | `lmstudio/<model>` | yok (loopback) |
| vLLM | `vllm/<model>` | yok (loopback) |
| OpenAI Uyumlu Özel | `gateway/model-a` | `GATEWAY_API_KEY` |

Ön ayarlardaki model listeleri güvenlik sınırı değil, düzenlenebilir varsayılanlardır. Özel bir sağlayıcı `chat_models` listesini açıkça bildirmelidir ve rota her zaman `provider/model` biçimindedir.

## Çoklu anahtar KeyPool

KeyPool, birden çok API anahtarını otomatik yedekleme stratejileriyle yönetir:

- `round_robin`: mevcut anahtarlar arasında sırayla döner
- `priority_failover`: sağlıklı olan en yüksek öncelikli anahtarı kullanır
- `least_used`: en az son isteğe sahip anahtarı seçer
- Otomatik soğuma: hata döndüren anahtarlar soğumaya alınır ve geçici olarak hariç tutulur

KeyPool yapılandırması `~/.config/fcode/workspaces.toml` içinde saklanır (yalıtım: çalışma alanı başına, çalışma alanının `.fcode/` dizinini asla kirletmez). Genel anahtarlar `~/.config/fcode/providers.toml` içinde yaşar.

### Örnek KeyPool yapılandırması

```toml
# ~/.config/fcode/providers.toml: global key pool
[providers.keypool]
mode = "round_robin"        # round_robin | priority_failover | least_used
cooldown_seconds = 300      # how long a key is excluded after an error

[[providers.keypool.keys]]
name = "openai-primary"
api_key_env = "OPENAI_API_KEY"
base_url = "https://api.openai.com/v1"
wire = "openai_responses"

[[providers.keypool.keys]]
name = "openrouter-fallback"
api_key_env = "OPENROUTER_API_KEY"
base_url = "https://openrouter.ai/api/v1"
wire = "openai_chat"
```

## Sağlayıcı ön ayarları

Ön ayarlar, **sizin** sağladığınız kimlik bilgileri için hazır yapılandırmalardır. Asla örtük olarak seçilmezler ve model listeleri güvenlik sınırı değil, düzenlenebilir varsayılanlardır.

Bir ön ayar, kimlik bilgisi ortam değişkeni mevcut olduğunda ya da anahtarsız loopback sunucuları için hemen kaydolur. Aynı ada sahip açık bir `providers.toml` girdisi her zaman kazanır. Ön ayar kaydını tamamen atlamak için `FCODE_DISABLE_PRESETS=1` ayarlayın.

| Ön ayar | Kimlik bilgisi | Wire |
|---|---|---|
| `openai` | `OPENAI_API_KEY` | `openai_responses` |
| `anthropic` | `ANTHROPIC_API_KEY` | `anthropic_messages` |
| `gemini` | `GEMINI_API_KEY` | `gemini_native` |
| `google-vertex` | Google Cloud ADC (API anahtarı yok) | `vertex` |
| `openrouter` | `OPENROUTER_API_KEY` | `openai_chat` |
| `deepseek` | `DEEPSEEK_API_KEY` | `openai_chat` |
| `xai` | `XAI_API_KEY` | `openai_chat` |
| `groq` | `GROQ_API_KEY` | `openai_chat` |
| `mistral` | `MISTRAL_API_KEY` | `openai_chat` |
| `together` | `TOGETHER_API_KEY` | `openai_chat` |
| `fireworks` | `FIREWORKS_API_KEY` | `openai_chat` |
| `cerebras` | `CEREBRAS_API_KEY` | `openai_chat` |
| `perplexity` | `PERPLEXITY_API_KEY` | `openai_chat` |
| `github-models` | `GITHUB_TOKEN` | `openai_chat` |
| `github-copilot` | `GITHUB_TOKEN` | `openai_chat` |
| `cohere` | `COHERE_API_KEY` | `openai_chat` |
| `huggingface` | `HF_TOKEN` | `openai_chat` |
| `azure-openai` | `AZURE_OPENAI_API_KEY` | `openai_chat` |
| `bedrock-gateway` | `BEDROCK_GATEWAY_API_KEY` | `openai_chat` |
| `vertex-gateway` | `VERTEX_GATEWAY_API_KEY` | `openai_chat` |
| `ollama` | yok (loopback) | `openai_chat` |
| `lmstudio` | yok (loopback) | `openai_chat` |
| `llamacpp` | yok (loopback) | `openai_chat` |
| `vllm` | yok (loopback) | `openai_chat` |
| `custom` | uç noktayı siz sağlarsınız | `openai_chat` |

Bu, 19 kimlik bilgisi ön ayarı (üç ağ geçidi şablonu dahil), bir ADC ön ayarı (`google-vertex`), bir `custom` şablonu ve 4 anahtarsız loopback sunucusudur: toplamda 25. `/connect` kataloğu 330 girdinin geri kalanını aynı beş wire protokolü üzerinden şablon olarak taşır.

Notlar:

- **`azure-openai`, `bedrock-gateway` ve `vertex-gateway` temel URL olmadan gelir.** Bunlar şablonlardır: kaydolabilmeleri için uç noktanızı ve dağıtım adlarınızı ekleyerek `providers.toml` içine kopyalayın.
- **Anahtarsız loopback ön ayarları** (`ollama` `127.0.0.1:11434`, `lmstudio` `1234`, `llamacpp` `8080`, `vllm` `8000`) kimlik bilgisi olmadan kaydolur ve bu makinede çalışması beklenir.
- **Model listeleri düzenlenebilir varsayılanlardır**; örneğin `openai` `gpt-5.2`, `gpt-5.2-mini`, `gpt-4.1`, `o4-mini` getirir; `anthropic` `claude-sonnet-4-5`, `claude-opus-4-1`, `claude-haiku-4-5` getirir; `ollama` `qwen2.5-coder:7b`, `llama3.3:70b`, `deepseek-r1:8b` getirir.
- **KeyPool entegrasyonu**: ön ayarlar otomatik yedekleme ve yük dengeleme için çoklu anahtar KeyPool ile birleştirilebilir.
- Bir kez kaydolduktan sonra bir ön ayara diğer herhangi bir rota gibi başvurulur: `openai/gpt-5.2`, `ollama/qwen2.5-coder:7b`, `anthropic/claude-sonnet-4-5`.

## Özel sağlayıcılar

Dosya: `~/.config/fcode/providers.toml` · şununla geçersiz kılın: `FCODE_PROVIDERS_FILE=/path/to/providers.toml`

```toml
[providers.ollama]
base_url = "http://127.0.0.1:11434/v1"
api_key_env = "OLLAMA_API_KEY"      # optional for loopback servers
wire = "openai_chat"                # openai_chat | openai_responses |
                                    # anthropic_messages | gemini_native
chat_models = ["llama3.2:3b"]
image_models = []

[providers.gateway]
base_url = "https://gateway.example.com/v1"
api_key_env = "GATEWAY_API_KEY"
wire = "openai_chat"
chat_models = ["model-a", "model-b"]
image_models = ["image-a"]
```

Yükleme anında uygulanan kurallar:

- `base_url` HTTPS veya loopback HTTP (`127.0.0.1` / `localhost`) olmalıdır.
- `api_key_env` bir ortam değişkeni adlandırır; ham anahtarlar asla TOML içinde saklanmaz. Yalnızca bir loopback sunucusu için atlanabilir.
- `chat_models` boş olmamalıdır.
- Özel bir sağlayıcı yerleşik bir ön ayar adını alamaz.
- `wire` varsayılan olarak `openai_chat` değerini alır; desteklenen değerler `openai_chat`, `openai_responses`, `anthropic_messages`, `gemini_native`, `vertex` (ADC) ve `ollama` (loopback için `openai_chat` takma adı). Desteklenmeyen katalog wire'ları (Bedrock, Azure, Vertex Anthropic rawPredict) görünür biçimde kullanılamaz olarak işaretlenir.
- Rota `provider/model` biçimindedir, örneğin `ollama/llama3.2:3b`.
- Masaüstü Ayarlar paneli bu dosyayı doğrulanmış bir Tauri komutuyla yazar. Değişiklikleri yüklemek için daemon'u yeniden başlatın. Aynı panel mevcut AI CLI yapılandırmalarından sağlayıcıları içe aktarır ve kayıtlı sağlayıcıları paylaşılan daemon API'leri üzerinden siler.

## İstek yolu

```text
route parse -> model list check -> governor -> HTTP -> JSON/SSE decode -> ModelStep
```

- Yönlendirmeler devre dışıdır; TLS rustls kullanır.
- İstek gövdeleri sınırlıdır (`MAX_REQUEST_BYTES`).
- HTTP hata gövdeleri dışarı verilmez, böylece bir üst kaynak bir kimlik bilgisini yankılayamaz.
- `Retry-After`, 429/502/503/504 için ayrıştırılır.
- `reasoning_content`, boş ama mevcut olanlar dahil, turlar arasında korunur.
- Araç kimlikleri ve argümanları korunur, böylece motor araç mesajlarını yeniden oynatabilir.
- Rota etiketindeki `#variant` son eki (örneğin masaüstü akıl yürütme rozetinden gelen `#high`) wire isteğinden önce çıkarılır; bu bir istemci ipucudur, model kimliğinin parçası değildir.
- Varsayılan `max_tokens`, seçilen model kataloğu çıktı sınırından türetilir ve istek başına veya `FCODE_MAX_TOKENS` aracılığıyla geçersiz kılınmadıkça 512..=65536 aralığına sıkıştırılır.
- **KeyPool**: yönetici, HTTP isteğini oluşturmadan önce yapılandırılmış stratejiye göre bir sonraki kullanılabilir anahtarı seçer.

Sağlayıcı katmanında hiçbir araç yürütülmez: motora bir `ModelStep` döndürür.

## Sağlık ve hazır durum

```bash
fcode doctor      # data dir, daemon, credentials, sibling binaries
fcode providers   # configured providers with readiness
fcode models      # ready providers, routes and capability
```

Aynı veri `GET /api/v1/providers` ve `GET /api/v1/models` tarafından sunulur. Masaüstü model seçici, sağlayıcısı hazır olmayan rotaları devre dışı bırakır.

::: warning Hazır durumu canlı bir istek değildir
"Bir kimlik bilgisi mevcut" ifadesi `ready` değerinin tek anlamıdır. Canlı yetenek iddiaları yürütme kanıtı gerektirir; deponun canlı kontrolleri isteğe bağlıdır ve CI tarafından asla sahte hale getirilmez.
:::

## Kanıt komutları

```bash
fcode doctor
fcode providers
fcode models

# opt-in live turn against a local server
fcode run --model ollama/qwen2.5-coder:7b \
  "Read README.md and summarize the architecture in three bullets."
```

Test paketi betikli aktarımlar ve gerçek SQLite journal'ları kullanır; ağ erişimi gerektirmez. `cargo nextest run -p fcode-provider` model listelerini, SSE birleştirmeyi, akıl yürütme korumayı, araç çağrısı birleştirmeyi ve arındırılmış hataları kapsar.

## İki adımlı kurulum ve Vertex AI

1. adımda bir sağlayıcı seçin (üstte algılanan yerel sunucular, altta popüler ve aranabilir katalog), ardından 2. adımda bir API anahtarı yapıştırın veya yerel sunucular için tek tıkla bağlantıyı ya da Vertex AI ADC'yi kullanın ve **Connect & Test** düğmesine basın. Gelişmiş kontroller (Base URL, wire, çoklu anahtar havuzu, headers, modeller) daraltılabilir **Advanced / Manual Edit** bölümündedir. CLI `fcode providers connect` ve TUI `/connect` aynı manuel bayrakları (`--base-url`, `--wire`, `--models`, `--key`, `--key-env`) paylaşır. CLI, TUI ve Masaüstü aynı daemon uç noktalarını çağırır, bu nedenle yetenekler aynıdır.

Google Vertex AI statik bir anahtar yerine Application Default Credentials kullanır: `GOOGLE_APPLICATION_CREDENTIALS` servis hesabı JWT'si, gcloud `application_default_credentials.json` authorized_user yenileme token'ı veya `gcloud auth application-default print-access-token`. Token'lar bellekte önbelleğe alınır ve süresi dolmadan önce yenilenir. Uç noktalar `global` ve bölgesel konumları destekler; Gemini gövdeleri `functionResponse` ve `thoughtSignature` alanlarını gidiş-dönüş korur ve önbelleğe alınmış ve akıl yürütme token kullanımını raporlar.
