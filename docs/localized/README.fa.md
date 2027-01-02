<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="../../assets/brand/fcode-mark-light.svg" />
    <img src="../../assets/brand/fcode-mark.svg" width="68" alt="fcode" />
  </picture>
</p>

<h1 align="center">fcode</h1>

<p align="center">
  <a href="../../README.md">English</a> · <a href="../../README.tr.md">Türkçe</a> · <strong>فارسی</strong>
</p>

<p align="center">
  <a href="https://github.com/ftooling/fcode/releases/latest"><img alt="آخرین نسخه" src="https://img.shields.io/github/v/release/ftooling/fcode?style=flat&label=release&color=e5484d" /></a>
  <a href="../../LICENSE"><img alt="AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-7dd3a8.svg" /></a>
</p>

fcode یک ایجنت کدنویسی متن‌باز و محلی‌محور (local-first) است که با Rust نوشته شده است. از آن در ترمینال، به‌عنوان برنامهٔ دسکتاپ، یا از طریق ادیتور خود استفاده کنید؛ نشست‌های شما به‌صورت پیش‌فرض روی دستگاه خودتان ذخیره می‌شوند.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="../../website/public/demo/fcode-desktop-session-light.webp" type="image/webp" />
    <img src="../../website/public/demo/fcode-desktop-session-dark.webp" width="840" alt="نشست دسکتاپ fcode در acme-api با فراخوانی ابزار، هدر Retry-After را اضافه می‌کند؛ دیف ویرایش فایلِ گسترش‌یافته و تست‌های موفق دیده می‌شوند." loading="eager" decoding="async" />
  </picture>
</p>

## نصب

**پیشنهادی:** اسکریپت نصب یک‌خطی. در Linux و macOS، ‏`install.sh` به `curl`، ‏`tar`، ‏`awk` و `sha256sum` یا `shasum` نیاز دارد و پیش از نصب، مجموع‌های کنترلی SHA-256 را بررسی می‌کند. در Windows، ‏`install.ps1` از `Get-FileHash` و `Expand-Archive` داخلی استفاده می‌کند و به ابزار اضافه‌ای نیاز ندارد.

**Linux و macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

<details>
<summary>روش‌های دیگر نصب</summary>

**npm**

```bash
npm install -g @ftooling/fcode    # Linux x64/arm64 (glibc)، ‏macOS x64/arm64، ‏Windows x64
```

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

SignPath Foundation پروژهٔ fcode را تأیید کرده است؛ امضای آزمایشی در CI فعال است و امضای تولیدی Authenticode پس از صدور گواهی انتشار HSM روشن می‌شود. تا آن زمان نسخه‌ها بدون امضا هستند و با `SHA256SUMS.txt` بررسی می‌شوند ([SECURITY.md](../../SECURITY.md) را ببینید).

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
    <source media="(prefers-color-scheme: light)" srcset="../../website/public/diagrams/architecture-light.svg" type="image/svg+xml" />
    <img src="../../website/public/diagrams/architecture-dark.svg" width="840" alt="نمودار: CLI، ‏TUI و دسکتاپ یک fcode-daemon و ژورنال SQLite را از طریق HTTP و SSE روی loopback به اشتراک می‌گذارند؛ MCP و ACP به‌صورت فرایندهای stdio جدا اجرا می‌شوند." loading="lazy" decoding="async" />
  </picture>
</p>

## بنچمارک‌ها

شواهد نسخهٔ v1.0.6 ([اجرا 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809)، [results.json](../../benchmarks/results.json)) همچنان آخرین مبنای ثبت‌شده است. یک نگه‌دارنده باید به‌صورت دستی `.github/workflows/benchmarks.yml` را با workflow dispatch اجرا کند، خروجی‌های رندرشدهٔ آن را commit کند و صفحه‌های منتشرشدهٔ benchmark را از همان خروجی رندرشده به‌روز کند تا `benchmarks/results.json` و harness JSON تازه شوند: راه‌اندازی گرم `fcode --version` در ۱٫۲۷ میلی‌ثانیه روی Ubuntu (و ۳۰٫۹۲ میلی‌ثانیه روی Windows)، اوج RSS برابر ۴٫۱ MiB برای همان دستور، ۴۶٬۲۶۹ ویرایش `LINE#HASH` در ثانیه و ۷ از ۷ (۱۰۰٪) در Hermes Harness-Bench. جدول‌های کامل و محدودیت‌ها: [docs/BENCHMARKS.md](../BENCHMARKS.md).

<details>
<summary>مقایسهٔ fcode با دیگران (مستندات بالادستی بررسی‌شده در ۲۰۲۶-۱۲-۲۳؛ نسخه‌های CLI اندازه‌گیری‌شده از اجرای 51396888809 و results.json)</summary>

| ابزار | ران‌تایم | رابط‌ها | ارائه‌دهنده‌ها | ویرایش و چندایجنتـی | پروتکل‌ها |
| --- | --- | --- | --- | --- | --- |
| **fcode** | Rust بومی | CLI، ‏TUI، دسکتاپ Tauri v2 | بیش از ۳۳۰ (`/connect`)، کاوش محلی، Vertex AI ADC، فهرست مجاز صریح | لنگرهای `LINE#HASH` + قفل فایل `/swarm` | کلاینت/سرور MCP، ‏ACP v1/v2، ‏OTLP |
| **Claude Code** | باینری بومی (نصب‌کنندهٔ npm؛ بدون ران‌تایم Node) | CLI، افزونه‌های IDE، برنامهٔ دسکتاپ | Anthropic، ‏Bedrock، ‏Vertex AI (ADC)، ‏Foundry | جایگزینی رشته + چک‌پوینت بازگشت؛ زیرایجنت‌ها / Agent Teams | ‏CLAUDE.md، ‏MCP، ‏Agent SDK (‏ACP از طریق آداپتور) |
| **OpenAI Codex** | Rust (باینری بومی؛ پوشش npm) | CLI، برنامهٔ دسکتاپ، افزونهٔ IDE | OpenAI، ‏Vertex AI (ADC)، ‏Bedrock، ارائه‌دهندگان سفارشی Responses، ‏Ollama/LM Studio محلی | اعمال پچ + ‏git diff + سندباکس؛ زیرایجنت‌ها | ‏AGENTS.md، ‏MCP (‏ACP از طریق آداپتور) |
| **OpenCode** | TypeScript (‏Bun) + دسکتاپ Rust | TUI، دسکتاپ، CLI، ‏IDE/ACP | ‏`models.dev` (`/connect`)، ‏Ollama/LM Studio/vLLM محلی، Vertex AI ADC | خواندن/ویرایش + دیف؛ ایجنت‌های build/plan + زیرایجنت‌ها | ‏AGENTS.md، ‏LSP، ‏MCP، ‏ACP v1 |
| **Cline** | TypeScript (‏Node/Bun) | VS Code، ‏JetBrains، ‏CLI، دسکتاپ Tauri | ابرهای اصلی از جمله Vertex AI + ‏Ollama/LM Studio محلی | دیف‌ها + چک‌پوینت‌ها؛ زیرکارها + تیم‌های چندایجنتـی | ‏`.clinerules`، مهارت‌ها، MCP، ‏ACP |
| **Goose** | هستهٔ Rust + دسکتاپ Electron | CLI، دسکتاپ، سرور ACP | بیش از ۸۵ ارائه‌دهنده از جمله Vertex AI + ‏Ollama محلی/درون‌فرایندی | حالت‌های تأیید + مجوز ابزار؛ زیرایجنت‌ها + دستورالعمل‌ها (recipes) | ‏`.goosehints`، بومیِ MCP، ‏ACP |
| **Continue** | TypeScript (مخزن فقط‌خواندنی، نسخهٔ نهایی 2.0.0) | VS Code، ‏JetBrains، ‏CLI | ارائه‌دهندگان `config.yaml` | تکمیل خودکار + اعمال؛ حالت ایجنت IDE + ‏CLI | ارائه‌دهندگان زمینه (context providers)، ‏MCP |
| **Zed Agent** | Rust بومی | Zed IDE | Zed / کلید خودتان / محلی | بازبینی بافر ادیتور؛ رشته‌های ایجنت | ‏ACP، ‏MCP |
| **Gemini CLI** | Node.js / TypeScript | CLI ترمینال، ‏ACP | Google Gemini + ‏Vertex AI (ADC/کلید) | ویرایش و شل مبتنی بر ابزار | ‏MCP، ‏ACP |
| **Aider** | Python CLI | CLI ترمینال | LiteLLM | جست‌وجو/جایگزینی + کامیت خودکار؛ معمار/ویرایشگر + نقشهٔ مخزن | فقط نقشهٔ مخزن (بدون MCP/ACP) |
| **pingdotgg/t3code** (control plane) | Electron + Node.js/TypeScript | رابط وب و موبایل برای اکشن orchestration، CLI `t3` | ابزارهای خارجی و پروتکل‌های ACP را هدایت می‌کند؛ بدون حلقهٔ مدل مستقل | ویرایش و ابزارها را به ابزارهای هدایت‌شده واگذار می‌کند؛ orchestration چند ابزار | ACP و orchestration ابزارهای خارجی |

نسخه‌های CLI اندازه‌گیری‌شده از اجرای [51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809) و [results.json](../../benchmarks/results.json) می‌آیند. نسخهٔ `pingdotgg/t3code` (۰٫۱٫۱۸، MIT) به‌عنوان یک `category: "control_plane"` record توسط اسکریپت‌های به‌روز شده در یک اجرای آینده تولید می‌شود؛ هنوز در `benchmarks/results.json` (schema 1) ثبت نشده است؛ هنگامی که ثبت شود، از مجموعهٔ CLI یک‌باینری خارج می‌شود. آن مجوز MIT دارد؛ ارجاع‌دهی کاملاً فکری است، نه وابسته به T3 Tools, Inc.، و هیچ برند T3 استفاده نمی‌شود. رشه‌های UX وب و موبایل آن در حوزه‌هایی هستند که fcode در حال حاضر عقب‌تر است.

</details>

## مستندات و امنیت

- راهنماها: [English](https://ftooling.dev/fcode/) · [Türkçe](https://ftooling.dev/fcode/tr/) · [معماری](../ARCHITECTURE.md) · [نقشهٔ راه](../ROADMAP.md) · [استانداردها](../STANDARDS.md) · [ارائه‌دهنده‌ها](../PROVIDERS.md) · [Swarm](../SWARM.md) · [MCP و ACP](../MCP_AND_ACP.md)
- [مشارکت](../../CONTRIBUTING.md) · [مجوزدهی](../../LICENSING.md) · [امنیت](../../SECURITY.md)، با گزارش خصوصی از طریق GitHub Private Vulnerability Reporting یا `security@ftooling.dev`.

## مجوز

[AGPL-3.0-or-later](../../LICENSE). حق نشر (C) ‏۲۰۲۶ ‏Furkan Köykıran.
