# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Homebrew formula template. The release workflow replaces the version, URLs,
# and SHA-256 values before publishing to the tap.

class Fcode < Formula
  desc "Native Rust coding-agent harness with TUI, Desktop, swarm and MCP/ACP"
  homepage "https://github.com/ftooling/fcode"
  version "1.0.7-rc.3"
  license "AGPL-3.0-or-later"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/ftooling/fcode/releases/download/v#{version}/fcode-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_RELEASE_SHA256"
    else
      url "https://github.com/ftooling/fcode/releases/download/v#{version}/fcode-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_RELEASE_SHA256"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/ftooling/fcode/releases/download/v#{version}/fcode-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_RELEASE_SHA256"
    else
      url "https://github.com/ftooling/fcode/releases/download/v#{version}/fcode-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_RELEASE_SHA256"
    end
  end

  def install
    bin.install "fcode", "fcode-daemon", "fcode-tui", "fcode-mcp"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/fcode --version")
  end
end
