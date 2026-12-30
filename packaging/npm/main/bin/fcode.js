#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
"use strict";

const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const PLATFORM_PACKAGES = Object.freeze({
  "linux-x64": {
    packageName: "@ftooling/fcode-linux-x64",
    binary: "fcode",
  },
  "linux-arm64": {
    packageName: "@ftooling/fcode-linux-arm64",
    binary: "fcode",
  },
  "darwin-x64": {
    packageName: "@ftooling/fcode-darwin-x64",
    binary: "fcode",
  },
  "darwin-arm64": {
    packageName: "@ftooling/fcode-darwin-arm64",
    binary: "fcode",
  },
  "win32-x64": {
    packageName: "@ftooling/fcode-win32-x64",
    binary: "fcode.exe",
  },
});

const SUPPORTED_PLATFORMS =
  "Linux x64 and arm64 (glibc), macOS x64 and arm64, Windows x64";

function isMusl(platform = process.platform) {
  if (platform !== "linux") return false;
  try {
    const report =
      process.report && typeof process.report.getReport === "function"
        ? process.report.getReport()
        : null;
    if (report && report.header) {
      return !report.header.glibcVersionRuntime;
    }
  } catch {
    return false;
  }
  return false;
}

function resolveTarget(
  platform = process.platform,
  arch = process.arch,
  musl = isMusl(platform),
) {
  if (platform === "linux" && musl) {
    throw new Error(
      `unsupported platform linux-${arch} (musl); prebuilt binaries require glibc. Supported platforms: ${SUPPORTED_PLATFORMS}.`,
    );
  }
  const target = PLATFORM_PACKAGES[`${platform}-${arch}`];
  if (!target) {
    throw new Error(
      `unsupported platform ${platform}-${arch}; supported platforms: ${SUPPORTED_PLATFORMS}.`,
    );
  }
  return target;
}

function findBinary(target) {
  let packageJson;
  try {
    packageJson = require.resolve(`${target.packageName}/package.json`);
  } catch (error) {
    if (error && error.code === "MODULE_NOT_FOUND") {
      throw new Error(
        `platform package ${target.packageName} is not installed. Reinstall @ftooling/fcode without --no-optional.`,
      );
    }
    throw error;
  }
  const binary = path.join(path.dirname(packageJson), "bin", target.binary);
  if (!fs.existsSync(binary)) {
    throw new Error(
      `platform package ${target.packageName} is missing ${target.binary}. Reinstall @ftooling/fcode.`,
    );
  }
  return binary;
}

function run(binary) {
  const child = spawn(binary, process.argv.slice(2), { stdio: "inherit" });
  const signals = ["SIGINT", "SIGTERM", "SIGHUP", "SIGQUIT"];
  const handlers = new Map();

  const cleanup = () => {
    for (const [signal, handler] of handlers) {
      process.removeListener(signal, handler);
    }
    handlers.clear();
  };

  for (const signal of signals) {
    const handler = () => {
      if (child.exitCode === null && child.signalCode === null) {
        try {
          child.kill(signal);
        } catch {
          // The child already exited.
        }
      }
    };
    handlers.set(signal, handler);
    process.on(signal, handler);
  }

  child.once("error", (error) => {
    cleanup();
    process.stderr.write(`fcode: cannot start ${binary}: ${error.message}\n`);
    process.exit(1);
  });

  child.once("exit", (code, signal) => {
    cleanup();
    if (signal) {
      try {
        process.kill(process.pid, signal);
      } catch {
        // Fall through to the numeric exit code.
      }
      const number = os.constants.signals[signal];
      process.exit(typeof number === "number" ? 128 + number : 1);
    }
    process.exit(code === null ? 1 : code);
  });
}

function main() {
  try {
    const target = resolveTarget();
    run(findBinary(target));
  } catch (error) {
    const message = error && error.message ? error.message : String(error);
    process.stderr.write(`fcode: ${message}\n`);
    process.exitCode = 1;
  }
}

if (require.main === module) {
  main();
}

module.exports = {
  PLATFORM_PACKAGES,
  isMusl,
  resolveTarget,
  findBinary,
};
