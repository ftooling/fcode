#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Build the @ftooling/fcode npm packages from published release archives.
// Every archive is verified against SHA256SUMS before anything is extracted.

import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const PLATFORMS = [
  {
    id: "linux-x64",
    triple: "x86_64-unknown-linux-gnu",
    extension: "tar.gz",
  },
  {
    id: "linux-arm64",
    triple: "aarch64-unknown-linux-gnu",
    extension: "tar.gz",
  },
  {
    id: "darwin-x64",
    triple: "x86_64-apple-darwin",
    extension: "tar.gz",
  },
  {
    id: "darwin-arm64",
    triple: "aarch64-apple-darwin",
    extension: "tar.gz",
  },
  {
    id: "win32-x64",
    triple: "x86_64-pc-windows-msvc",
    extension: "zip",
  },
].map((platform) => {
  const [os, cpu] = platform.id.split("-");
  return { ...platform, os, cpu };
});

const PACKAGE_SCOPE = "@ftooling";

function parseArgs(argv) {
  const options = {
    archives: path.join(root, "release-assets"),
    out: path.join(root, "dist", "npm"),
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--archives" || arg === "--out") {
      const value = argv[index + 1];
      if (!value) throw new Error(`missing value for ${arg}`);
      options[arg.slice(2)] = path.resolve(value);
      index += 1;
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  return options;
}

function readWorkspaceVersion() {
  const cargo = readFileSync(path.join(root, "Cargo.toml"), "utf8");
  const match = /\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m.exec(
    cargo,
  );
  if (!match) {
    throw new Error("could not read the workspace version from Cargo.toml");
  }
  return match[1];
}

function archiveNames(version) {
  return PLATFORMS.map((platform) => ({
    platform,
    filename: `fcode-v${version}-${platform.triple}.${platform.extension}`,
  }));
}

function requiredBinaries(platform) {
  // fcode-sandbox.exe is optional: published Windows releases may not contain
  // it, so it is packed when present but never required.
  if (platform.os === "win32") {
    return ["fcode.exe", "fcode-daemon.exe", "fcode-tui.exe", "fcode-mcp.exe"];
  }
  return ["fcode", "fcode-daemon", "fcode-tui", "fcode-mcp"];
}

function sha256File(file) {
  const hash = createHash("sha256");
  hash.update(readFileSync(file));
  return hash.digest("hex");
}

function parseChecksums(sumsPath) {
  if (!existsSync(sumsPath)) {
    throw new Error(`missing SHA256SUMS at ${sumsPath}`);
  }
  const entries = new Map();
  const text = readFileSync(sumsPath, "utf8");
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    const match = /^(\S+)\s+\*?(.+)$/.exec(line);
    if (!match) continue;
    const digest = match[1].toLowerCase();
    let name = match[2].trim();
    name = name.replace(/^\*/, "").replace(/^\.\//, "");
    if (!entries.has(name)) {
      entries.set(name, { digests: new Set(), malformed: false });
    }
    const entry = entries.get(name);
    if (/^[0-9a-f]{64}$/.test(digest)) {
      entry.digests.add(digest);
    } else {
      entry.malformed = true;
    }
  }
  return entries;
}

function verifyArchives(archivesDir, version) {
  const entries = parseChecksums(path.join(archivesDir, "SHA256SUMS"));
  const verified = [];
  for (const { platform, filename } of archiveNames(version)) {
    const archivePath = path.join(archivesDir, filename);
    if (!existsSync(archivePath)) {
      throw new Error(`missing release archive: ${filename}`);
    }
    const entry = entries.get(filename);
    if (!entry) {
      throw new Error(`SHA256SUMS has no entry for ${filename}`);
    }
    if (entry.malformed || entry.digests.size === 0) {
      throw new Error(
        `SHA256SUMS has a malformed digest for ${filename} (expected 64 hex digits)`,
      );
    }
    if (entry.digests.size > 1) {
      throw new Error(
        `SHA256SUMS has conflicting digests for ${filename}; refusing an ambiguous build`,
      );
    }
    const expected = [...entry.digests][0];
    const actual = sha256File(archivePath);
    if (actual !== expected) {
      throw new Error(
        `SHA256 mismatch for ${filename}: expected ${expected}, got ${actual}`,
      );
    }
    verified.push({ platform, filename, archivePath });
  }
  return verified;
}

function toForwardSlashes(value) {
  return value.split(path.sep).join("/").replace(/\\/g, "/");
}

function relativeToolPath(fromDir, targetPath) {
  const relative = path.relative(fromDir, targetPath);
  return relative ? toForwardSlashes(relative) : ".";
}

function spawnFailureMessage(command, result) {
  if (result.error) return result.error.message;
  if (result.signal) return `${command} was terminated by ${result.signal}`;
  return `${command} exited with ${result.status}`;
}

function listArchiveMembers(archivePath) {
  const archiveDir = path.dirname(archivePath);
  const archiveName = path.basename(archivePath);
  if (archivePath.endsWith(".tar.gz")) {
    const result = spawnSync("tar", ["-tzf", archiveName], {
      encoding: "utf8",
      cwd: archiveDir,
    });
    if (result.error) {
      throw new Error(
        `cannot list ${archiveName}: ${result.error.message}`,
      );
    }
    if (result.status !== 0) {
      throw new Error(
        `cannot list ${archiveName}: ${spawnFailureMessage("tar", result)}`,
      );
    }
    return result.stdout.split(/\r?\n/).filter((line) => line.length > 0);
  }
  const attempts = [
    ["unzip", ["-Z1", archiveName], false],
    ["7z", ["l", "-ba", "-slt", archiveName], true],
    ["tar", ["-tf", archiveName], false],
  ];
  let lastError = "no listing tool available";
  for (const [command, args, is7z] of attempts) {
    const result = spawnSync(command, args, {
      encoding: "utf8",
      cwd: archiveDir,
    });
    if (result.error) {
      lastError = result.error.message;
      continue;
    }
    if (result.status !== 0) {
      lastError = spawnFailureMessage(command, result);
      continue;
    }
    if (is7z) {
      const entries = [];
      for (const line of result.stdout.split(/\r?\n/)) {
        if (!line.startsWith("Path = ")) continue;
        const member = line.slice("Path = ".length);
        if (
          entries.length === 0 &&
          path.resolve(archiveDir, member) ===
            path.resolve(archiveDir, archiveName)
        ) {
          continue;
        }
        entries.push(member);
      }
      return entries;
    }
    return result.stdout.split(/\r?\n/).filter((line) => line.length > 0);
  }
  throw new Error(`cannot list ${archiveName}: ${lastError}`);
}

function validateArchiveMembers(archivePath, members, expectedTop) {
  const filename = path.basename(archivePath);
  if (members.length === 0) {
    throw new Error(`archive ${filename} has no members`);
  }
  for (const raw of members) {
    const normalized = raw.replace(/\\/g, "/");
    if (normalized.startsWith("/") || /^[A-Za-z]:/.test(normalized)) {
      throw new Error(`archive ${filename} has an absolute member path: ${raw}`);
    }
    let relative = normalized;
    while (relative.startsWith("./")) relative = relative.slice(2);
    const trimmed = relative.endsWith("/")
      ? relative.slice(0, -1)
      : relative;
    const segments = trimmed.split("/");
    if (
      segments.some(
        (segment) => segment === "" || segment === "." || segment === "..",
      )
    ) {
      throw new Error(`archive ${filename} has an unsafe member path: ${raw}`);
    }
    if (segments[0] !== expectedTop) {
      throw new Error(
        `archive ${filename} has a member outside ${expectedTop}: ${raw}`,
      );
    }
  }
}

function extractArchive(archivePath, destination) {
  const archiveDir = path.dirname(archivePath);
  const archiveName = path.basename(archivePath);
  const relativeDestination = relativeToolPath(archiveDir, destination);
  if (archivePath.endsWith(".tar.gz")) {
    const result = spawnSync(
      "tar",
      ["-xzf", archiveName, "-C", relativeDestination],
      { stdio: "inherit", cwd: archiveDir },
    );
    if (result.error) {
      throw new Error(
        `cannot extract ${archiveName}: ${result.error.message}`,
      );
    }
    if (result.status !== 0) {
      throw new Error(
        `cannot extract ${archiveName}: ${spawnFailureMessage("tar", result)}`,
      );
    }
    return;
  }
  const attempts = [
    ["unzip", ["-q", archiveName, "-d", relativeDestination]],
    ["7z", ["x", "-y", `-o${relativeDestination}`, archiveName]],
    ["tar", ["-xf", archiveName, "-C", relativeDestination]],
  ];
  let lastError = "no extraction tool available";
  for (const [command, args] of attempts) {
    const result = spawnSync(command, args, {
      stdio: "inherit",
      cwd: archiveDir,
    });
    if (!result.error && result.status === 0) return;
    lastError = spawnFailureMessage(command, result);
  }
  throw new Error(`cannot extract ${archiveName}: ${lastError}`);
}

function isPrereleaseVersion(version) {
  return /^\d+\.\d+\.\d+-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*$/.test(version);
}

function isStableVersion(version) {
  return /^\d+\.\d+\.\d+$/.test(version);
}

function copyMainPackage(outRoot, version) {
  const templateDir = path.join(root, "packaging", "npm", "main");
  const templatePath = path.join(templateDir, "package.json");
  const manifest = JSON.parse(readFileSync(templatePath, "utf8"));
  const templateVersion = manifest.version;
  if (!isStableVersion(templateVersion)) {
    throw new Error(
      `packaging/npm/main/package.json must stay pinned to a stable version (found ${templateVersion})`,
    );
  }
  if (templateVersion !== version && !isPrereleaseVersion(version)) {
    throw new Error(
      `packaging/npm/main/package.json version ${templateVersion} does not match workspace version ${version}`,
    );
  }
  const optional = manifest.optionalDependencies || {};
  const expectedNames = PLATFORMS.map(
    (platform) => `${PACKAGE_SCOPE}/fcode-${platform.id}`,
  );
  const actualNames = Object.keys(optional).sort();
  if (
    JSON.stringify(actualNames) !== JSON.stringify(expectedNames.sort())
  ) {
    throw new Error(
      `packaging/npm/main/package.json optionalDependencies must list ${expectedNames.join(", ")}`,
    );
  }
  for (const name of expectedNames) {
    if (optional[name] !== templateVersion) {
      throw new Error(
        `packaging/npm/main/package.json optional dependency ${name} must be ${templateVersion}`,
      );
    }
  }

  const mainDir = path.join(outRoot, "main");
  mkdirSync(path.join(mainDir, "bin"), { recursive: true });
  const outputManifest =
    templateVersion === version
      ? manifest
      : {
          ...manifest,
          version,
          optionalDependencies: Object.fromEntries(
            Object.keys(optional).map((name) => [name, version]),
          ),
        };
  writeFileSync(
    path.join(mainDir, "package.json"),
    `${JSON.stringify(outputManifest, null, 2)}\n`,
  );
  copyFileSync(
    path.join(templateDir, "bin", "fcode.js"),
    path.join(mainDir, "bin", "fcode.js"),
  );
  chmodSync(path.join(mainDir, "bin", "fcode.js"), 0o755);
  copyFileSync(
    path.join(templateDir, "README.md"),
    path.join(mainDir, "README.md"),
  );
  copyFileSync(path.join(root, "LICENSE"), path.join(mainDir, "LICENSE"));
}

function buildPlatformPackage(platform, version, archivePath, workDir, outRoot) {
  const expectedTop = `fcode-v${version}-${platform.triple}`;
  const members = listArchiveMembers(archivePath);
  validateArchiveMembers(archivePath, members, expectedTop);

  const extractDir = path.join(workDir, platform.id);
  mkdirSync(extractDir, { recursive: true });
  extractArchive(archivePath, extractDir);

  const topDirectories = readdirSync(extractDir, { withFileTypes: true }).filter(
    (entry) => entry.isDirectory(),
  );
  if (
    topDirectories.length !== 1 ||
    topDirectories[0].name !== expectedTop
  ) {
    throw new Error(
      `archive for ${platform.id} must contain exactly the top-level directory ${expectedTop}`,
    );
  }
  const sourceDir = path.join(extractDir, expectedTop);
  const packageName = `${PACKAGE_SCOPE}/fcode-${platform.id}`;
  const packageDir = path.join(outRoot, `fcode-${platform.id}`);
  const binDir = path.join(packageDir, "bin");
  mkdirSync(binDir, { recursive: true });

  const programs = readdirSync(sourceDir, { withFileTypes: true }).filter(
    (entry) => entry.isFile() && entry.name.startsWith("fcode"),
  );
  const available = new Set(programs.map((entry) => entry.name));
  for (const required of requiredBinaries(platform)) {
    if (!available.has(required)) {
      throw new Error(`archive for ${platform.id} is missing ${required}`);
    }
  }
  for (const program of programs) {
    const source = path.join(sourceDir, program.name);
    const destination = path.join(binDir, program.name);
    copyFileSync(source, destination);
    if (platform.os !== "win32") {
      const mode = statSync(source).mode & 0o777;
      if (process.platform !== "win32" && (mode & 0o111) === 0) {
        throw new Error(
          `archive for ${platform.id} has a non-executable program: ${program.name}`,
        );
      }
      chmodSync(destination, mode | 0o755);
    }
  }

  writeFileSync(
    path.join(packageDir, "index.js"),
    [
      '"use strict";',
      'const path = require("node:path");',
      'module.exports = path.join(__dirname, "bin");',
      "",
    ].join("\n"),
  );
  const mainManifest = JSON.parse(
    readFileSync(path.join(root, "packaging", "npm", "main", "package.json"), "utf8"),
  );
  const manifest = {
    name: packageName,
    version,
    description: `Native fcode programs for ${platform.id}.`,
    license: mainManifest.license || "AGPL-3.0-or-later",
    homepage: mainManifest.homepage || "https://ftooling.dev/fcode/",
    repository: mainManifest.repository || {
      type: "git",
      url: "git+https://github.com/ftooling/fcode.git",
    },
    author: mainManifest.author,
    bugs: mainManifest.bugs,
    funding: mainManifest.funding,
    keywords: mainManifest.keywords,
    os: [platform.os],
    cpu: [platform.cpu],
    main: "index.js",
    files: ["index.js", "bin", "LICENSE", "README.md"],
    preferUnplugged: true,
    engines: { node: ">=18" },
    publishConfig: { access: "public" },
  };
  writeFileSync(
    path.join(packageDir, "package.json"),
    `${JSON.stringify(manifest, null, 2)}\n`,
  );
  copyFileSync(
    path.join(root, "packaging", "npm", "main", "README.md"),
    path.join(packageDir, "README.md"),
  );
  copyFileSync(path.join(root, "LICENSE"), path.join(packageDir, "LICENSE"));
}

function main() {
  const options = parseArgs(process.argv.slice(2));
  const version = readWorkspaceVersion();
  const verified = verifyArchives(options.archives, version);

  const workDir = mkdtempSync(path.join(tmpdir(), "fcode-npm-build-"));
  try {
    rmSync(options.out, { recursive: true, force: true });
    mkdirSync(options.out, { recursive: true });
    copyMainPackage(options.out, version);
    for (const { platform, archivePath } of verified) {
      buildPlatformPackage(platform, version, archivePath, workDir, options.out);
    }
  } finally {
    rmSync(workDir, { recursive: true, force: true });
  }
  console.log(
    `built ${PLATFORMS.length + 1} npm packages for fcode ${version} in ${options.out}`,
  );
}

try {
  main();
} catch (error) {
  const message = error && error.message ? error.message : String(error);
  process.stderr.write(`npm-package-build: ${message}\n`);
  process.exit(1);
}
