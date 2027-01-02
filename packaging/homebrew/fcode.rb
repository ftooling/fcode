# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran

class Fcode < Formula
  desc "Native Rust coding-agent harness with TUI, Desktop, swarm and MCP/ACP"
  homepage "https://github.com/ftooling/fcode"
  license "AGPL-3.0-or-later"

  on_macos do
    on_arm do
      url "https://github.com/ftooling/fcode/releases/download/v1.2.0/fcode-v1.2.0-aarch64-apple-darwin.tar.gz"
      sha256 "d1627e54c7840760f37219b2290aec48613cd7ae0de75d3437a2cdf4f11acc78"
    end

    on_intel do
      url "https://github.com/ftooling/fcode/releases/download/v1.2.0/fcode-v1.2.0-x86_64-apple-darwin.tar.gz"
      sha256 "82629c9b28498a62a1fec09965692f91fc3352a71061763168f2e13dade069cd"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/ftooling/fcode/releases/download/v1.2.0/fcode-v1.2.0-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "71a69a4bc3776c000d52535403726ca0f84600fcc68a2f93c1fb95c454f502cb"
    end

    on_intel do
      url "https://github.com/ftooling/fcode/releases/download/v1.2.0/fcode-v1.2.0-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "43d80569ab94df806b082b6335c11db7d38a8296fae5eaadb9d373b91237dfa4"
    end
  end

  def install
    bin.install "fcode", "fcode-daemon", "fcode-tui", "fcode-mcp"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/fcode --version")
  end
end
