# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran

class Fcode < Formula
  desc "Native Rust coding-agent harness with TUI, Desktop, swarm and MCP/ACP"
  homepage "https://github.com/ftooling/fcode"
  license "AGPL-3.0-or-later"

  on_macos do
    on_arm do
      url "https://github.com/ftooling/fcode/releases/download/v1.0.10/fcode-v1.0.10-aarch64-apple-darwin.tar.gz"
      sha256 "c52e0fbf1cbed78c25549b3b784bcfc041ae91005a287bdcce32bcbfc7b304c7"
    end

    on_intel do
      url "https://github.com/ftooling/fcode/releases/download/v1.0.10/fcode-v1.0.10-x86_64-apple-darwin.tar.gz"
      sha256 "596d14150de6c4577cd3af43f7f87b8ddb3c6631ef708033571df46929bc06d6"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/ftooling/fcode/releases/download/v1.0.10/fcode-v1.0.10-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "46359d535dfd8e180e4b105dc43ba4d54a3d840d0ae23c086b07887c15fe685e"
    end

    on_intel do
      url "https://github.com/ftooling/fcode/releases/download/v1.0.10/fcode-v1.0.10-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "9b10eef9fc437c6323c45eb024d07c3a5b09dfe6558bea16843591f48093f835"
    end
  end

  def install
    bin.install "fcode", "fcode-daemon", "fcode-tui", "fcode-mcp"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/fcode --version")
  end
end
