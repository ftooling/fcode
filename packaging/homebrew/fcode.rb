# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran

class Fcode < Formula
  desc "Native Rust coding-agent harness with TUI, Desktop, swarm and MCP/ACP"
  homepage "https://github.com/ftooling/fcode"
  license "AGPL-3.0-or-later"

  on_macos do
    on_arm do
      url "https://github.com/ftooling/fcode/releases/download/v1.2.0/fcode-v1.2.0-aarch64-apple-darwin.tar.gz"
      sha256 "a16ff053168267191e1cbb5c1ef4b66675d6fc5f6b494b8c291ed55099760992"
    end

    on_intel do
      url "https://github.com/ftooling/fcode/releases/download/v1.2.0/fcode-v1.2.0-x86_64-apple-darwin.tar.gz"
      sha256 "a549966cf65f991bd60fa76c927d74906dc86ebfe4d50e6b896a65d4cfd22959"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/ftooling/fcode/releases/download/v1.2.0/fcode-v1.2.0-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "1fb243d7e541e5b2937f6e6dc1f8cf1c0aea38aec999613f5bd90967e08b5586"
    end

    on_intel do
      url "https://github.com/ftooling/fcode/releases/download/v1.2.0/fcode-v1.2.0-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "b1933083bf935d6f51bbc6b9b69086ff997edd021827daa83759fb8a430b9369"
    end
  end

  def install
    bin.install "fcode", "fcode-daemon", "fcode-tui", "fcode-mcp"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/fcode --version")
  end
end
