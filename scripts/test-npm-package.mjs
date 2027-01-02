#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// End-to-end test for the @ftooling/fcode npm packages: build from fixture
// release archives, reject a wrong digest, pack, install from tarballs in a
// clean folder, run fcode --version, and verify launcher behavior.

import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(import.meta.url);
const buildScript = path.join(root, "scripts", "build-npm-packages.mjs");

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

function workspaceVersion() {
  const cargo = readFileSync(path.join(root, "Cargo.toml"), "utf8");
  const match = /\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m.exec(
    cargo,
  );
  if (!match) throw new Error("could not read the workspace version");
  return match[1];
}

function requiredBinaries(platform) {
  if (platform.os === "win32") {
    return ["fcode.exe", "fcode-daemon.exe", "fcode-tui.exe", "fcode-mcp.exe"];
  }
  return ["fcode", "fcode-daemon", "fcode-tui", "fcode-mcp"];
}

function optionalBinaries(platform) {
  return platform.os === "win32" ? ["fcode-sandbox.exe"] : [];
}

function platformPrograms(platform, { includeOptional = false } = {}) {
  return includeOptional
    ? [...requiredBinaries(platform), ...optionalBinaries(platform)]
    : requiredBinaries(platform);
}

function sha256File(file) {
  const hash = createHash("sha256");
  hash.update(readFileSync(file));
  return hash.digest("hex");
}

function findFcodeBinary() {
  const index = process.argv.indexOf("--fcode-bin");
  if (index !== -1) {
    const value = process.argv[index + 1];
    if (!value) throw new Error("missing value for --fcode-bin");
    const resolved = path.resolve(value);
    if (!existsSync(resolved)) {
      throw new Error(`--fcode-bin does not exist: ${resolved}`);
    }
    return resolved;
  }
  for (const candidate of [
    path.join(root, "target", "debug", "fcode.exe"),
    path.join(root, "target", "debug", "fcode"),
  ]) {
    if (existsSync(candidate)) return candidate;
  }
  if (process.platform === "win32") {
    throw new Error("Windows tests need --fcode-bin or target/debug/fcode.exe");
  }
  return null;
}

function npmCliPath() {
  const candidates = [
    process.env.npm_execpath,
    path.join(
      path.dirname(process.execPath),
      "node_modules",
      "npm",
      "bin",
      "npm-cli.js",
    ),
    path.join(
      path.dirname(process.execPath),
      "..",
      "lib",
      "node_modules",
      "npm",
      "bin",
      "npm-cli.js",
    ),
    "/usr/lib/node_modules/npm/bin/npm-cli.js",
    "/usr/share/nodejs/npm/bin/npm-cli.js",
  ];
  return candidates.find(
    (candidate) =>
      candidate && /\.[cm]?js$/i.test(candidate) && existsSync(candidate),
  );
}

function npmCmdPath() {
  if (process.platform !== "win32") return null;
  const candidates = [
    process.env.npm_execpath,
    path.join(path.dirname(process.execPath), "npm.cmd"),
  ];
  return candidates.find(
    (candidate) =>
      candidate && /\.cmd$/i.test(candidate) && existsSync(candidate),
  );
}

function runNpm(args, options = {}) {
  const cli = npmCliPath();
  if (cli) {
    return spawnSync(process.execPath, [cli, ...args], {
      encoding: "utf8",
      ...options,
    });
  }
  if (process.platform === "win32") {
    return spawnSync(`"${npmCmdPath() || "npm.cmd"}"`, args, {
      encoding: "utf8",
      shell: true,
      ...options,
    });
  }
  return spawnSync("npm", args, {
    encoding: "utf8",
    ...options,
  });
}

function createTar(archivePath, stagingDir, topName) {
  const archiveDir = path.dirname(archivePath);
  const archiveName = path.basename(archivePath);
  const relativeStaging = path.relative(archiveDir, stagingDir);
  const stagingArg =
    relativeStaging.split(path.sep).join("/").replace(/\\/g, "/") || ".";
  const result = spawnSync(
    "tar",
    ["-czf", archiveName, "-C", stagingArg, topName],
    { encoding: "utf8", cwd: archiveDir },
  );
  if (result.error || result.status !== 0) {
    const reason = result.error
      ? result.error.message
      : result.signal
        ? `terminated by ${result.signal}`
        : result.stderr;
    throw new Error(`tar failed: ${reason}`);
  }
}

let crcTable = null;
function crc32(buffer) {
  if (!crcTable) {
    crcTable = new Uint32Array(256);
    for (let index = 0; index < 256; index += 1) {
      let value = index;
      for (let bit = 0; bit < 8; bit += 1) {
        value = value & 1 ? 0xedb88320 ^ (value >>> 1) : value >>> 1;
      }
      crcTable[index] = value >>> 0;
    }
  }
  let crc = 0xffffffff;
  for (const byte of buffer) {
    crc = crcTable[(crc ^ byte) & 0xff] ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function createZip(archivePath, files) {
  const localParts = [];
  const centralParts = [];
  let offset = 0;
  const dosDate = ((2026 - 1980) << 9) | (1 << 5) | 1;
  for (const file of files) {
    const name = Buffer.from(file.name, "utf8");
    const data = Buffer.isBuffer(file.data)
      ? file.data
      : Buffer.from(file.data);
    const crc = crc32(data);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0x0800, 6);
    local.writeUInt16LE(0, 8);
    local.writeUInt16LE(0, 10);
    local.writeUInt16LE(dosDate, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(name.length, 26);
    local.writeUInt16LE(0, 28);
    localParts.push(local, name, data);

    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE((3 << 8) | 20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0x0800, 8);
    central.writeUInt16LE(0, 10);
    central.writeUInt16LE(0, 12);
    central.writeUInt16LE(dosDate, 14);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(data.length, 20);
    central.writeUInt32LE(data.length, 24);
    central.writeUInt16LE(name.length, 28);
    central.writeUInt16LE(0, 30);
    central.writeUInt16LE(0, 32);
    central.writeUInt16LE(0, 34);
    central.writeUInt16LE(0, 36);
    central.writeUInt32LE(
      ((0o100000 | ((file.mode || 0o755) & 0o777)) << 16) >>> 0,
      38,
    );
    central.writeUInt32LE(offset, 42);
    centralParts.push(central, name);
    offset += local.length + name.length + data.length;
  }
  const centralDirectory = Buffer.concat(centralParts);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(0, 4);
  end.writeUInt16LE(0, 6);
  end.writeUInt16LE(files.length, 8);
  end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(centralDirectory.length, 12);
  end.writeUInt32LE(offset, 16);
  end.writeUInt16LE(0, 20);
  writeFileSync(
    archivePath,
    Buffer.concat([...localParts, centralDirectory, end]),
  );
}

function writeFixtureFile(file, content, executable) {
  writeFileSync(file, content);
  if (executable) chmodSync(file, 0o755);
}

function buildFixtureArchives(
  work,
  archivesDir,
  version,
  fcodeBin,
  hostId,
  { includeOptional = false } = {},
) {
  mkdirSync(archivesDir, { recursive: true });
  const stagingRoot = path.join(
    work,
    `staging-${path.basename(archivesDir)}`,
  );
  for (const platform of PLATFORMS) {
    const topName = `fcode-v${version}-${platform.triple}`;
    const staging = path.join(stagingRoot, platform.id);
    const topDir = path.join(staging, topName);
    mkdirSync(topDir, { recursive: true });
    const isHost = platform.id === hostId;
    for (const name of platformPrograms(platform, { includeOptional })) {
      const destination = path.join(topDir, name);
      const isMainBinary =
        isHost && name === (platform.os === "win32" ? "fcode.exe" : "fcode");
      if (isMainBinary && fcodeBin) {
        copyFileSync(fcodeBin, destination);
        if (platform.os !== "win32") chmodSync(destination, 0o755);
      } else if (
        isMainBinary &&
        platform.os !== "win32" &&
        !fcodeBin
      ) {
        writeFixtureFile(
          destination,
          [
            "#!/bin/sh",
            'if [ "$1" = "--version" ]; then',
            `  printf 'fcode %s (commit fixture)\\n' '${version}'`,
            "  exit 0",
            "fi",
            'printf "%s\\n" "$@"',
            "exit 0",
            "",
          ].join("\n"),
          true,
        );
      } else {
        writeFixtureFile(
          destination,
          platform.os === "win32"
            ? `fixture program ${name}\n`
            : "#!/bin/sh\nexit 0\n",
          platform.os !== "win32",
        );
      }
    }
    writeFixtureFile(path.join(topDir, "README.md"), "fixture readme\n", false);
    writeFixtureFile(path.join(topDir, "LICENSE"), "fixture license\n", false);
    const archivePath = path.join(
      archivesDir,
      `${topName}.${platform.extension}`,
    );
    if (platform.extension === "tar.gz") {
      createTar(archivePath, staging, topName);
    } else {
      const files = readdirSync(topDir).map((name) => ({
        name: `${topName}/${name}`,
        data: readFileSync(path.join(topDir, name)),
        mode: statSync(path.join(topDir, name)).mode & 0o777,
      }));
      createZip(archivePath, files);
    }
  }
}

function writeChecksums(archivesDir, version) {
  const lines = PLATFORMS.map((platform) => {
    const filename = `fcode-v${version}-${platform.triple}.${platform.extension}`;
    return `${sha256File(path.join(archivesDir, filename))}  ${filename}`;
  });
  writeFileSync(path.join(archivesDir, "SHA256SUMS"), `${lines.join("\n")}\n`);
}

function escapeRegExp(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

async function waitFor(check, timeoutMs, message) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (check()) return;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  throw new Error(message);
}

function shellQuote(value) {
  return `'${value.replace(/'/g, `'\\''`)}'`;
}

function runShim(shimPath, args, cwd) {
  if (process.platform === "win32") {
    return spawnSync(`"${shimPath}"`, args, {
      encoding: "utf8",
      cwd,
      shell: true,
    });
  }
  return spawnSync(shimPath, args, { encoding: "utf8", cwd });
}

function parseNpmPack(result, label) {
  let parsed;
  try {
    parsed = JSON.parse(result.stdout.trim());
  } catch (error) {
    throw new Error(`${label}: invalid npm pack JSON: ${error.message}`);
  }
  const entries = Array.isArray(parsed) ? parsed : Object.values(parsed);
  return entries.map((entry) => ({
    ...entry,
    files: (entry.files || []).map((file) => ({
      ...file,
      path: String(file.path).replace(/\\/g, "/"),
    })),
  }));
}

async function main() {
  const version = workspaceVersion();
  const fcodeBin = findFcodeBinary();
  const hostId = `${process.platform}-${process.arch}`;
  const hostPlatform = PLATFORMS.find((platform) => platform.id === hostId);
  assert.ok(hostPlatform, `unsupported test host: ${hostId}`);

  const work = mkdtempSync(path.join(tmpdir(), "fcode-npm-test-"));
  try {
    const archivesDir = path.join(work, "archives");
    buildFixtureArchives(work, archivesDir, version, fcodeBin, hostId);
    writeChecksums(archivesDir, version);

    const badDir = path.join(work, "archives-bad");
    cpSync(archivesDir, badDir, { recursive: true });
    const badSumsPath = path.join(badDir, "SHA256SUMS");
    const badLines = readFileSync(badSumsPath, "utf8").trimEnd().split("\n");
    const [digest, filename] = badLines[0].split(/\s+/);
    badLines[0] = `${digest[0] === "0" ? "1" : "0"}${digest.slice(1)}  ${filename}`;
    writeFileSync(badSumsPath, `${badLines.join("\n")}\n`);
    const badOut = path.join(work, "out-bad");
    const badBuild = spawnSync(
      process.execPath,
      [buildScript, "--archives", badDir, "--out", badOut],
      { encoding: "utf8" },
    );
    assert.notEqual(badBuild.status, 0, "wrong digest must stop the build");
    assert.match(
      `${badBuild.stdout}\n${badBuild.stderr}`,
      /SHA256 mismatch/i,
    );
    assert.equal(existsSync(badOut), false);

    const winName = `fcode-v${version}-x86_64-pc-windows-msvc.zip`;
    const maliciousCases = [
      [
        "traversal",
        `fcode-v${version}-x86_64-pc-windows-msvc/../escape.txt`,
        /unsafe member path/i,
      ],
      ["absolute", "/tmp/escape.txt", /absolute member path/i],
      ["foreign", "other-dir/escape.txt", /outside fcode-v/i],
    ];
    for (const [label, memberName, pattern] of maliciousCases) {
      const maliciousDir = path.join(work, `archives-${label}`);
      cpSync(archivesDir, maliciousDir, { recursive: true });
      createZip(path.join(maliciousDir, winName), [
        { name: memberName, data: "escape\n", mode: 0o644 },
      ]);
      writeChecksums(maliciousDir, version);
      const maliciousOut = path.join(work, `out-${label}`);
      const maliciousBuild = spawnSync(
        process.execPath,
        [buildScript, "--archives", maliciousDir, "--out", maliciousOut],
        { encoding: "utf8" },
      );
      assert.notEqual(
        maliciousBuild.status,
        0,
        `${label} archive member must be rejected`,
      );
      assert.match(
        `${maliciousBuild.stdout}\n${maliciousBuild.stderr}`,
        pattern,
      );
    }

    const outDir = path.join(work, "out");
    const build = spawnSync(
      process.execPath,
      [buildScript, "--archives", archivesDir, "--out", outDir],
      { encoding: "utf8" },
    );
    if (build.status !== 0) {
      throw new Error(
        `package build failed (${build.status}):\n${build.stdout}\n${build.stderr}`,
      );
    }

    const mainDir = path.join(outDir, "main");
    const mainManifest = JSON.parse(
      readFileSync(path.join(mainDir, "package.json"), "utf8"),
    );
    assert.equal(mainManifest.name, "@ftooling/fcode");
    assert.equal(mainManifest.version, version);
    assert.equal(mainManifest.license, "AGPL-3.0-or-later");
    assert.equal(mainManifest.bin.fcode, "bin/fcode.js");
    assert.equal(mainManifest.main, "bin/fcode.js");
    assert.equal(mainManifest.scripts, undefined);
    assert.deepEqual(mainManifest.publishConfig, {
      access: "public",
    });
    const expectedPackageNames = PLATFORMS.map(
      (platform) => `@ftooling/fcode-${platform.id}`,
    ).sort();
    assert.deepEqual(
      Object.keys(mainManifest.optionalDependencies).sort(),
      expectedPackageNames,
    );
    for (const name of expectedPackageNames) {
      assert.equal(mainManifest.optionalDependencies[name], version);
    }
    const readme = readFileSync(path.join(mainDir, "README.md"), "utf8");
    const expectedReadme = readFileSync(
      path.join(root, "packaging", "npm", "main", "README.md"),
      "utf8",
    );
    assert.equal(readme, expectedReadme);
    assert.ok(Array.isArray(mainManifest.keywords) && mainManifest.keywords.includes("coding-agent"));
    assert.equal(mainManifest.bugs?.url, "https://github.com/ftooling/fcode/issues");
    assert.equal(mainManifest.funding?.url, "https://github.com/sponsors/furkankoykiran");
    assert.match(
      readFileSync(path.join(mainDir, "LICENSE"), "utf8"),
      /GNU AFFERO GENERAL PUBLIC LICENSE/,
    );

    for (const platform of PLATFORMS) {
      const packageDir = path.join(outDir, `fcode-${platform.id}`);
      const manifest = JSON.parse(
        readFileSync(path.join(packageDir, "package.json"), "utf8"),
      );
      assert.equal(manifest.name, `@ftooling/fcode-${platform.id}`);
      assert.equal(manifest.version, version);
      assert.deepEqual(manifest.os, [platform.os]);
      assert.deepEqual(manifest.cpu, [platform.cpu]);
      assert.equal(manifest.license, "AGPL-3.0-or-later");
      assert.equal(manifest.scripts, undefined);
      assert.equal(manifest.preferUnplugged, true);
      assert.deepEqual(manifest.publishConfig, {
        access: "public",
      });
      const binDir = path.join(packageDir, "bin");
      const files = readdirSync(binDir).sort();
      assert.deepEqual(files, requiredBinaries(platform).sort());
      for (const name of files) {
        const file = path.join(binDir, name);
        assert.ok(statSync(file).isFile());
        if (process.platform !== "win32" && platform.os !== "win32") {
          assert.ok((statSync(file).mode & 0o111) !== 0);
        }
      }
    }

    const archivesWithOptional = path.join(work, "archives-with-optional");
    buildFixtureArchives(
      work,
      archivesWithOptional,
      version,
      fcodeBin,
      hostId,
      { includeOptional: true },
    );
    writeChecksums(archivesWithOptional, version);
    const outWithOptional = path.join(work, "out-with-optional");
    const buildWithOptional = spawnSync(
      process.execPath,
      [
        buildScript,
        "--archives",
        archivesWithOptional,
        "--out",
        outWithOptional,
      ],
      { encoding: "utf8" },
    );
    if (buildWithOptional.status !== 0) {
      throw new Error(
        `package build with optional program failed (${buildWithOptional.status}):\n${buildWithOptional.stdout}\n${buildWithOptional.stderr}`,
      );
    }
    const winPlatform = PLATFORMS.find((platform) => platform.os === "win32");
    const winDir = path.join(outWithOptional, "fcode-win32-x64");
    assert.deepEqual(
      readdirSync(path.join(winDir, "bin")).sort(),
      platformPrograms(winPlatform, { includeOptional: true }).sort(),
    );
    const optionalTarballsDir = path.join(work, "tarballs-with-optional");
    mkdirSync(optionalTarballsDir, { recursive: true });
    const optionalPack = runNpm(
      [
        "pack",
        "--json",
        "--ignore-scripts",
        "--pack-destination",
        optionalTarballsDir,
      ],
      { cwd: winDir },
    );
    assert.equal(
      optionalPack.status,
      0,
      `npm pack failed for optional win32 package:\n${optionalPack.stderr}`,
    );
    const optionalPacked = parseNpmPack(
      optionalPack,
      "optional win32 package",
    );
    assert.deepEqual(
      optionalPacked[0].files.map((file) => file.path).sort(),
      [
        "LICENSE",
        "README.md",
        "index.js",
        "package.json",
        ...platformPrograms(winPlatform, { includeOptional: true }).map(
          (name) => `bin/${name}`,
        ),
      ].sort(),
    );

    const tarballsDir = path.join(work, "tarballs");
    mkdirSync(tarballsDir, { recursive: true });
    const tarballs = new Map();
    for (const dirName of [
      ...PLATFORMS.map((platform) => `fcode-${platform.id}`),
      "main",
    ]) {
      const result = runNpm(
        [
          "pack",
          "--json",
          "--ignore-scripts",
          "--pack-destination",
          tarballsDir,
        ],
        { cwd: path.join(outDir, dirName) },
      );
      if (result.status !== 0) {
        throw new Error(
          `npm pack failed for ${dirName}:\n${result.stdout}\n${result.stderr}`,
        );
      }
      const packed = parseNpmPack(result, dirName);
      assert.equal(packed.length, 1);
      const expectedPackedFiles =
        dirName === "main"
          ? ["LICENSE", "README.md", "bin/fcode.js", "package.json"]
          : [
              "LICENSE",
              "README.md",
              "index.js",
              "package.json",
              ...requiredBinaries(
                PLATFORMS.find((platform) => dirName === `fcode-${platform.id}`),
              ).map((name) => `bin/${name}`),
            ];
      assert.deepEqual(
        packed[0].files.map((file) => file.path).sort(),
        expectedPackedFiles.sort(),
        `unexpected packed files in ${dirName}`,
      );
      tarballs.set(
        packed[0].name,
        path.join(tarballsDir, packed[0].filename),
      );
    }
    assert.equal(tarballs.size, PLATFORMS.length + 1);

    const cleanDir = path.join(work, "clean");
    mkdirSync(cleanDir);
    const hostPackageName = `@ftooling/fcode-${hostId}`;
    const fileSpec = (target) =>
      `file:${path.relative(cleanDir, target).split(path.sep).join("/")}`;
    writeFileSync(
      path.join(cleanDir, "package.json"),
      `${JSON.stringify(
        {
          name: "fcode-npm-install-test",
          private: true,
          dependencies: {
            "@ftooling/fcode": fileSpec(tarballs.get("@ftooling/fcode")),
            [hostPackageName]: fileSpec(tarballs.get(hostPackageName)),
          },
        },
        null,
        2,
      )}\n`,
    );
    const install = runNpm(
      [
        "install",
        "--offline",
        "--ignore-scripts",
        "--no-audit",
        "--no-fund",
        "--no-package-lock",
        "--loglevel=error",
      ],
      { cwd: cleanDir },
    );
    if (install.status !== 0) {
      throw new Error(
        `npm install from tarballs failed:\n${install.stdout}\n${install.stderr}`,
      );
    }
    const installedHostDir = path.join(
      cleanDir,
      "node_modules",
      "@ftooling",
      `fcode-${hostId}`,
      "bin",
    );
    for (const name of requiredBinaries(hostPlatform)) {
      assert.ok(existsSync(path.join(installedHostDir, name)));
    }

    const localShim = path.join(
      cleanDir,
      "node_modules",
      ".bin",
      process.platform === "win32" ? "fcode.cmd" : "fcode",
    );
    assert.ok(existsSync(localShim), "missing local fcode bin shim");
    const versionRun = runShim(localShim, ["--version"], cleanDir);
    if (versionRun.status !== 0) {
      throw new Error(
        `fcode --version failed:\n${versionRun.stdout}\n${versionRun.stderr}`,
      );
    }
    assert.match(
      versionRun.stdout,
      new RegExp(`^fcode ${escapeRegExp(version)}\\b`, "m"),
      `unexpected fcode --version output: ${versionRun.stdout}`,
    );

    const globalPrefix = path.join(work, "global");
    const globalInstall = runNpm(
      [
        "install",
        "-g",
        "--prefix",
        globalPrefix,
        "--offline",
        "--ignore-scripts",
        "--no-audit",
        "--no-fund",
        "--loglevel=error",
        tarballs.get("@ftooling/fcode"),
        tarballs.get(hostPackageName),
      ],
      { cwd: work },
    );
    if (globalInstall.status !== 0) {
      throw new Error(
        `npm install -g from tarballs failed:\n${globalInstall.stdout}\n${globalInstall.stderr}`,
      );
    }
    const globalShim =
      process.platform === "win32"
        ? path.join(globalPrefix, "fcode.cmd")
        : path.join(globalPrefix, "bin", "fcode");
    assert.ok(existsSync(globalShim), "missing global fcode bin shim");
    const globalVersion = runShim(globalShim, ["--version"], work);
    assert.equal(globalVersion.status, 0, globalVersion.stderr);
    assert.match(
      globalVersion.stdout,
      new RegExp(`^fcode ${escapeRegExp(version)}\\b`, "m"),
    );

    const launcherTemplate = path.join(
      root,
      "packaging",
      "npm",
      "main",
      "bin",
      "fcode.js",
    );
    const launcher = require(launcherTemplate);
    assert.throws(
      () => launcher.resolveTarget("linux", "x64", true),
      /musl/,
    );
    assert.throws(
      () => launcher.resolveTarget("freebsd", "x64", false),
      /unsupported platform freebsd-x64/,
    );
    assert.equal(
      launcher.resolveTarget("linux", "x64", false).packageName,
      "@ftooling/fcode-linux-x64",
    );
    assert.equal(
      launcher.resolveTarget("win32", "x64", false).packageName,
      "@ftooling/fcode-win32-x64",
    );

    const cleanRequire = createRequire(path.join(cleanDir, "package.json"));
    const installedPackage = cleanRequire("@ftooling/fcode");
    assert.equal(typeof installedPackage.resolveTarget, "function");
    assert.equal(
      installedPackage.resolveTarget("linux", "x64", false).packageName,
      "@ftooling/fcode-linux-x64",
    );

    const installedLauncher = path.join(
      cleanDir,
      "node_modules",
      "@ftooling",
      "fcode",
      "bin",
      "fcode.js",
    );
    const preload = path.join(work, "preload-freebsd.cjs");
    writeFileSync(
      preload,
      'Object.defineProperty(process, "platform", { value: "freebsd" });\n',
    );
    const unsupported = spawnSync(
      process.execPath,
      ["--require", preload, installedLauncher, "--version"],
      { encoding: "utf8", cwd: cleanDir },
    );
    assert.equal(unsupported.status, 1);
    assert.match(unsupported.stderr, /fcode: unsupported platform freebsd-/);

    const hostBinary = path.join(
      installedHostDir,
      hostPlatform.os === "win32" ? "fcode.exe" : "fcode",
    );
    if (process.platform === "win32") {
      copyFileSync(process.execPath, hostBinary);
    } else {
      writeFileSync(
        hostBinary,
        `#!/bin/sh\nexec ${shellQuote(process.execPath)} "$@"\n`,
      );
      chmodSync(hostBinary, 0o755);
    }
    const helper = path.join(work, "helper.cjs");
    writeFileSync(
      helper,
      [
        '"use strict";',
        'const fs = require("node:fs");',
        "const args = process.argv.slice(2);",
        'if (args[0] === "--exit") process.exit(Number(args[1]));',
        'if (args[0] === "--args") {',
        '  process.stdout.write(`${JSON.stringify(args.slice(1))}\\n`);',
        "  process.exit(0);",
        "}",
        'if (args[0] === "--wait") {',
        "  fs.writeFileSync(args[1], String(process.pid));",
        "  setInterval(() => {}, 1000);",
        "}",
        "",
      ].join("\n"),
    );

    const passArgs = spawnSync(
      process.execPath,
      [installedLauncher, helper, "--args", "one", "two words"],
      { encoding: "utf8", cwd: cleanDir },
    );
    assert.equal(passArgs.status, 0, passArgs.stderr);
    assert.equal(passArgs.stdout.trim(), JSON.stringify(["one", "two words"]));

    const exitRun = spawnSync(
      process.execPath,
      [installedLauncher, helper, "--exit", "42"],
      { encoding: "utf8", cwd: cleanDir },
    );
    assert.equal(exitRun.status, 42);

    if (process.platform !== "win32") {
      const pidFile = path.join(work, "helper.pid");
      const child = spawn(
        process.execPath,
        [installedLauncher, helper, "--wait", pidFile],
        { cwd: cleanDir, stdio: "ignore" },
      );
      const exitPromise = new Promise((resolve) => {
        child.once("exit", (code, signal) => resolve({ code, signal }));
      });
      await waitFor(
        () => existsSync(pidFile) && readFileSync(pidFile, "utf8").length > 0,
        5000,
        "helper did not start",
      );
      const helperPid = Number(readFileSync(pidFile, "utf8"));
      child.kill("SIGTERM");
      const outcome = await Promise.race([
        exitPromise,
        new Promise((_, reject) =>
          setTimeout(() => reject(new Error("launcher did not exit")), 5000),
        ),
      ]);
      assert.equal(outcome.signal, "SIGTERM");
      await waitFor(
        () => {
          try {
            process.kill(helperPid, 0);
            return false;
          } catch {
            return true;
          }
        },
        5000,
        "helper child was not forwarded the signal",
      );
    }

    console.log("NPM_PACKAGE_TEST_OK");
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

await main();
