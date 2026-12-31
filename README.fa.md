<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/fcode-mark-light.svg" />
    <img src="assets/brand/fcode-mark.svg" width="68" alt="fcode" />
  </picture>
</p>

<h1 align="center">fcode</h1>

<p align="center">
  <a href="README.md">English</a> | <a href="README.tr.md">Türkçe</a> | <strong>فارسی</strong>
</p>

<p align="center">
  <a href="https://github.com/ftooling/fcode/releases/latest"><img alt="آخرین نسخه" src="https://img.shields.io/github/v/release/ftooling/fcode?label=release" /></a>
  <a href="LICENSE"><img alt="AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg" /></a>
</p>

fcode یک ایجنت کدنویسی متن‌باز و محلی‌محور (local-first) است که با Rust نوشته شده است. از آن در ترمینال، به‌عنوان برنامهٔ دسکتاپ، یا از طریق ACP در ادیتور خود استفاده کنید. هر سه رابط به یک دیمن محلی و یک ژورنال نشست SQLite مشترک متصل‌اند، پس کاری را که در ترمینال شروع می‌کنید می‌توانید روی دسکتاپ ادامه دهید.

<p align="center">
  <a href="https://ftooling.dev/fcode/">مستندات</a> · <a href="#نصب">نصب</a> · <a href="#گام‌های-نخست">گام‌های نخست</a> · <a href="#چه-کاری-می‌تواند-انجام-دهد">قابلیت‌ها</a> · <a href="#ارائه‌دهنده‌ها">ارائه‌دهنده‌ها</a> · <a href="#مستندات-و-امنیت">مستندات و امنیت</a>
</p>

![نمایش fcode](assets/demo.gif)

## نصب

**macOS و Linux**

```bash
curl -fsSL https://ftooling.dev/fcode/install.sh | sh
```

**Windows (PowerShell)**

```powershell
irm https://ftooling.dev/fcode/install.ps1 | iex
```

<details>
<summary>روش‌های دیگر نصب</summary>

**Homebrew (macOS و Linux)**

```bash
brew install ftooling/tap/fcode
```

**Scoop (Windows)**

```powershell
scoop bucket add fcode https://github.com/ftooling/scoop-bucket; scoop install fcode
```

**یک بار با npx امتحان کنید**

```bash
npx @ftooling/fcode
```

**برنامهٔ دسکتاپ برای Windows**

نصب‌کننده در [آخرین نسخه](https://github.com/ftooling/fcode/releases/latest) قرار دارد. هنوز امضا نشده است؛ دانلود را با `SHA256SUMS.txt` بررسی کنید.

**از سورس**

مراحل ساخت و پیش‌نیازها در [راهنمای شروع به کار](https://ftooling.dev/fcode/getting-started#install-from-source) آمده است.

</details>

امضای رایگان کد را [SignPath.io](https://signpath.io/) فراهم می‌کند و گواهی از [SignPath Foundation](https://signpath.org/) است.

SignPath Foundation پروژهٔ fcode را تأیید کرده است؛ امضای آزمایشی در CI فعال است و امضای تولیدی Authenticode پس از صدور گواهی انتشار HSM روشن می‌شود. تا آن زمان نسخه‌ها بدون امضا هستند و با `SHA256SUMS.txt` بررسی می‌شوند ([SECURITY.md](SECURITY.md) را ببینید).

## گام‌های نخست

```bash
fcode            # رابط ترمینالی تعاملی (TUI) در فضای کاری فعلی
fcode doctor     # بررسی باینری‌ها، پوشهٔ داده و کلیدهای ارائه‌دهنده
fcode run "..."  # اجرای یک‌باره و بدون رابط تعاملی
```

## چه کاری می‌تواند انجام دهد

- **کوچک و سریع.** با Rust نوشته شده است؛ بدون Node.js، ‏Python یا Electron. دستور `fcode --version` در ۱٫۲۷ میلی‌ثانیه پاسخ می‌دهد و دیمن پس‌زمینه هنگام بی‌کاری به ۱۵ MiB نیاز دارد.
- **یک نشست در همه‌جا.** در ترمینال شروع کنید و در برنامهٔ دسکتاپ ادامه دهید. هر دو یک نشست را نشان می‌دهند.
- **ویرایش‌های قابل بازگشت.** اگر خط‌ها از زمانی که fcode آن‌ها را خوانده تغییر کرده باشند، ویرایش رد می‌شود و `/undo` وضعیت قبلی را برمی‌گرداند.
- **دستورها در سندباکس اجرا می‌شوند.** Landlock در Linux، ‏Seatbelt در macOS و AppContainer در Windows. اگر سندباکس روی دستگاه شما شروع نشود، دستور اجرا نمی‌شود. (نشست‌های راه‌دور WSL و SSH هنوز سندباکس ندارند.)
- **هر مدلی که دوست دارید.** مدل‌های محلی از طریق Ollama، ‏LM Studio، ‏llama.cpp یا vLLM، یا کلید خودتان برای یک ارائه‌دهنده از فهرست `/connect`. مواردی که fcode هنوز نمی‌تواند با آن‌ها صحبت کند، در همان فهرست مشخص شده‌اند.
- **بیش از یک ایجنت.** دستور `/swarm` برنامه می‌ریزد، می‌گذارد یک منتقد آن را به چالش بکشد، سپس کار را میان چند ایجنت تقسیم می‌کند.
- **بدون ریسک امتحان کنید.** دستور `fcode run --worktree=try "..."` در کپی جداگانهٔ مخزن شما کار می‌کند. پیش از اعمال هر چیز، دیف (diff) را می‌خوانید.
- **گسترش‌پذیر.** مهارت‌ها (skills)، افزونه‌ها و سرورهای MCP. ادیتورها از طریق ACP وصل می‌شوند.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="website/public/diagrams/architecture-light.svg" type="image/svg+xml" />
    <img src="website/public/diagrams/architecture-dark.svg" width="840" alt="نمودار: CLI، ‏TUI و دسکتاپ یک fcode-daemon و ژورنال SQLite را از طریق HTTP و SSE روی loopback به اشتراک می‌گذارند؛ MCP و ACP به‌صورت فرایندهای stdio جدا اجرا می‌شوند." loading="lazy" decoding="async" />
  </picture>
</p>

## بنچمارک‌ها

شواهد نسخهٔ v1.0.6 ([اجرا 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809)، [results.json](benchmarks/results.json)): راه‌اندازی گرم `fcode --version` در ۱٫۲۷ میلی‌ثانیه روی Ubuntu (و ۳۰٫۹۲ میلی‌ثانیه روی Windows)، اوج RSS برابر ۴٫۱ MiB برای همان دستور، ۴۶٬۲۶۹ ویرایش `LINE#HASH` در ثانیه و ۷ از ۷ (۱۰۰٪) در Hermes Harness-Bench. جدول‌های کامل: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

<details>
<summary>مقایسه با ایجنت‌های دیگر (مقادیر اندازه‌گیری‌شده و بررسی‌شده در سپتامبر ۲۰۲۶)</summary>

مقادیر اندازه‌گیری‌شده از اجرای [51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809) و [results.json](benchmarks/results.json) می‌آیند. خانه‌های خالی یعنی چیزی اندازه‌گیری نشده است، نه اینکه قابلیت وجود ندارد. خانه‌های «پشتیبانی نمی‌شود» فقط پس از بررسی مستندات یا صفحهٔ ارائه‌دهندهٔ آن محصول ثبت شده‌اند. ارقام راه‌اندازی و RSS، گرم و روی Ubuntu هستند.

| ایجنت | راه‌اندازی `--version` | اوج RSS | ‏`LINE#HASH` در ثانیه | Hermes Harness-Bench |
| --- | ---: | ---: | ---: | ---: |
| **fcode** | **۱٫۲۷ میلی‌ثانیه** | **۴٫۱ MiB** | **۴۶٬۲۶۹** | **۷/۷ (۱۰۰٪)** |
| opencode | ۷۸۵٫۲۱ میلی‌ثانیه | ۴۹۳٫۸ MiB |  |  |
| Codex CLI | ۲۹٫۸۳ میلی‌ثانیه | ۴۰٫۴ MiB |  |  |
| Claude Code |  |  |  |  |
| Gemini CLI |  |  |  |  |
| Aider |  |  |  |  |
| goose |  |  |  |  |
| Continue |  |  |  |  |
| Zed Agent |  |  |  |  |

| ایجنت | استک | رابط‌ها | ارائه‌دهنده‌ها | نکات |
| --- | --- | --- | --- | --- |
| **fcode** | Rust (بومی) | CLI، ‏TUI، دسکتاپ، سرور ACP | Anthropic، ‏OpenAI، ‏Gemini، ‏OpenRouter، محلی (Ollama/LM Studio/llama.cpp/vLLM) و موارد دیگر | سندباکس سیستم‌عامل؛ ویرایش `LINE#HASH` با `/undo`؛ ‏`/swarm`؛ ‏MCP و ACP |
| **opencode** | TypeScript | TUI، دسکتاپ، وب | بیش از ۷۵ ارائه‌دهنده از طریق Models.dev، به‌علاوهٔ محلی | LSP؛ ایجنت‌های build/plan؛ اشتراک نشست |
| **Codex CLI** | Rust + TypeScript | CLI، ‏IDE، ابری | مدل‌های OpenAI + کلید خودتان | سندباکس؛ ایجنت ابری Codex؛ مهارت‌ها |
| **Claude Code** | TypeScript | CLI، ‏IDE، وب، دسکتاپ | مدل‌های Anthropic + Bedrock/Vertex | زیرایجنت‌ها؛ هوک‌ها؛ مهارت‌ها؛ MCP |
| **goose** | هستهٔ Rust + دسکتاپ Electron | CLI، دسکتاپ، سرور ACP | بیش از ۸۵ ارائه‌دهنده، از جمله Vertex AI + Ollama محلی/درون‌فرایندی | حالت‌های تأیید + مجوز ابزار؛ زیرایجنت‌ها + دستورالعمل‌ها (recipes)؛ ‏`.goosehints`؛ بومیِ MCP؛ ‏ACP |
| **Continue** | TypeScript (مخزن فقط‌خواندنی، نسخهٔ نهایی 2.0.0) | VS Code، ‏JetBrains، ‏CLI | ارائه‌دهندگان `config.yaml` | تکمیل خودکار + اعمال؛ حالت ایجنت IDE + CLI؛ ارائه‌دهندگان زمینه (context providers)؛ ‏MCP |
| **Zed Agent** | Rust بومی | Zed IDE | Zed / کلید خودتان / محلی | بازبینی بافر ادیتور؛ رشته‌های ایجنت؛ ‏ACP؛ ‏MCP |
| **Gemini CLI** | Node.js / TypeScript | CLI ترمینال، ‏ACP | Google Gemini + Vertex AI (ADC/کلید) | ویرایش و شل مبتنی بر ابزار؛ ‏MCP؛ ‏ACP |
| **Aider** | Python CLI | CLI ترمینال | LiteLLM | جست‌وجو/جایگزینی + کامیت خودکار؛ معمار/ویرایشگر + نقشهٔ مخزن؛ فقط نقشهٔ مخزن (بدون MCP/ACP) |

نسخه‌های CLI اندازه‌گیری‌شده از اجرای [51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809) و [results.json](benchmarks/results.json) می‌آیند.

</details>

## ارائه‌دهنده‌ها

در TUI دستور `/connect` را اجرا کنید، یا یک کلید محیطی (environment key) تنظیم کنید:

| ارائه‌دهنده | متغیر محیطی |
| --- | --- |
| Anthropic | `ANTHROPIC_API_KEY` |
| OpenAI | `OPENAI_API_KEY` |
| OpenRouter | `OPENROUTER_API_KEY` |
| Gemini | `GEMINI_API_KEY` |
| xAI | `XAI_API_KEY` |
| DeepSeek | `DEEPSEEK_API_KEY` |
| Groq | `GROQ_API_KEY` |
| Ollama (محلی) | `OLLAMA_HOST` |
| LM Studio (محلی) | `LMSTUDIO_HOST` |

همهٔ ارائه‌دهنده‌ها، از جمله نقاط پایانی سازگار با OpenAI و احراز هویت اشتراکی: [راهنمای ارائه‌دهنده‌ها](https://ftooling.dev/fcode/providers).

## مستندات و امنیت

- راهنماها: [English](https://ftooling.dev/fcode/) · [Türkçe](https://ftooling.dev/fcode/tr/) · [معماری](docs/ARCHITECTURE.md) · [نقشهٔ راه](docs/ROADMAP.md) · [استانداردها](docs/STANDARDS.md) · [ارائه‌دهنده‌ها](docs/PROVIDERS.md) · [Swarm](docs/SWARM.md) · [MCP و ACP](docs/MCP_AND_ACP.md)
- [مشارکت](CONTRIBUTING.md) · [مجوزدهی](LICENSING.md) · [امنیت](SECURITY.md)، با گزارش خصوصی از طریق GitHub Private Vulnerability Reporting یا `security@ftooling.dev`.

## مجوز

[AGPL-3.0-or-later](LICENSE). حق نشر (C) ‏۲۰۲۶ ‏Furkan Köykıran.
