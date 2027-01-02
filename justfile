set shell := ["bash", "-euo", "pipefail", "-c"]
export XWIN_ARCH := "x86_64"

fmt-check:
    cargo fmt --all -- --check

lint:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo nextest run --workspace

deny:
    cargo deny check

win-check:
    cargo xwin check --workspace --all-targets --target x86_64-pc-windows-msvc

win-check-xwin:
    #!/usr/bin/env bash
    set -euo pipefail
    cache="${XWIN_CACHE_DIR:-$HOME/.cache/xwin}/xwin"
    cargo xwin check --workspace --all-targets --target x86_64-pc-windows-msvc
    touch "$cache/.fcode-xwin-ready"
    echo "win-check-xwin: full MSVC CRT gate passed"

desktop-rust:
    cd apps/desktop/src-tauri && cargo fmt --all -- --check
    cd apps/desktop/src-tauri && TAURI_CONFIG='{"bundle":{"externalBin":[]}}' cargo clippy --locked --all-targets -- -D warnings
    cd apps/desktop/src-tauri && TAURI_CONFIG='{"bundle":{"externalBin":[]}}' cargo test --locked --all-targets

desktop-check:
    pnpm --dir apps/desktop typecheck
    pnpm --dir apps/desktop test
    pnpm --dir apps/desktop build

desktop-e2e:
    pnpm --dir apps/desktop build
    pnpm --dir apps/desktop test:e2e

docs-check:
    scripts/check-bench-claims.sh
    node --test scripts/generate-release-notes.test.mjs
    node --test scripts/sync-models-dev.test.mjs

brand-check:
    scripts/check-brand-assets.sh

hygiene-check:
    scripts/check-repo-hygiene.sh

language-check:
    bash scripts/test-source-language.sh
    bash scripts/check-source-language.sh

bindings-check:
    node --test scripts/check-bindings-drift.test.mjs
    node scripts/check-bindings-drift.mjs

npm-package-test:
    node scripts/test-npm-package.mjs

release-fidelity-check:
    bash scripts/check-release-fidelity.sh

ci-hardening:
    zizmor .github/workflows
    actionlint .github/workflows/*.yml

website-check:
    pnpm --dir website install --frozen-lockfile
    pnpm --dir website build
    node scripts/check-site-sitemap.mjs
    node scripts/check-site-i18n-seo.mjs

website-e2e:
    pnpm --dir website build
    pnpm --dir website test:e2e

ci: fmt-check lint test deny win-check desktop-rust desktop-check desktop-e2e docs-check brand-check hygiene-check language-check bindings-check npm-package-test release-fidelity-check website-check website-e2e ci-hardening
    @echo "ALL LOCAL CI GATES PASSED"

verify-release-candidate: ci
    cargo build --release --workspace --bins
    bash scripts/check-release-fidelity.sh target/release/fcode target/release/fcode-daemon target/release/fcode-tui target/release/fcode-mcp
    cargo run --release -p fcode-eval -- --mode stub --json /tmp/fcode-eval-ctrf.json
    @echo "RELEASE CANDIDATE VERIFICATION PASSED"

verify-verticals:
    #!/usr/bin/env bash
    set -euo pipefail
    for rel in ../ftooling-fsecurity/vertical-template ../ftooling-fsecurity/fsecurity ../ftooling-fsecurity/freverse ../ftooling-fmath/fmath; do
      if [ -d "$rel" ]; then
        echo "=== VERIFYING $rel ==="
        (cd "$rel" && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace)
      else
        echo "SKIP missing sibling repo: $rel"
      fi
    done

win-binaries:
    cargo xwin build --release --target x86_64-pc-windows-msvc -p fcode-cli -p fcode-tui -p fcode-mcp

win-sidecars:
    mkdir -p apps/desktop/src-tauri/binaries
    cp target/x86_64-pc-windows-msvc/release/fcode.exe apps/desktop/src-tauri/binaries/fcode-x86_64-pc-windows-msvc.exe
    cp target/x86_64-pc-windows-msvc/release/fcode-daemon.exe apps/desktop/src-tauri/binaries/fcode-daemon-x86_64-pc-windows-msvc.exe
    cp target/x86_64-pc-windows-msvc/release/fcode-tui.exe apps/desktop/src-tauri/binaries/fcode-tui-x86_64-pc-windows-msvc.exe
    cp target/x86_64-pc-windows-msvc/release/fcode-mcp.exe apps/desktop/src-tauri/binaries/fcode-mcp-x86_64-pc-windows-msvc.exe

desktop-win: win-binaries win-sidecars
    cd apps/desktop && pnpm tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc

stage-win: win-binaries desktop-win
    mkdir -p /mnt/c/fcode-runtime/bin
    cp target/x86_64-pc-windows-msvc/release/fcode-daemon.exe /mnt/c/fcode-runtime/bin/
    cp target/x86_64-pc-windows-msvc/release/fcode-tui.exe /mnt/c/fcode-runtime/bin/
    cp target/x86_64-pc-windows-msvc/release/fcode.exe /mnt/c/fcode-runtime/bin/
    cp target/x86_64-pc-windows-msvc/release/fcode-mcp.exe /mnt/c/fcode-runtime/bin/
    cp apps/desktop/src-tauri/target/x86_64-pc-windows-msvc/release/fcode-desktop.exe /mnt/c/fcode-runtime/bin/
    cp apps/desktop/src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/fcode_1.2.0-rc.1_x64-setup.exe /mnt/c/fcode-runtime/bin/

visual-verify:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ ! -f /mnt/c/fcode-runtime/bin/fcode-desktop.exe ]; then
      echo "NOT_READY: fcode-desktop.exe is not staged; run just stage-win."
      exit 2
    fi
    mkdir -p /mnt/c/fcode-runtime/visual
    cp scripts/visual-windows.ps1 scripts/printwindow.ps1 scripts/cdp-demo.cjs /mnt/c/fcode-runtime/visual/
    powershell.exe -NoProfile -NonInteractive -InputFormat None -ExecutionPolicy Bypass -File 'C:\fcode-runtime\visual\visual-windows.ps1' </dev/null
