// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
//
// Loopback-only mock GitHub Releases API used by the Windows v1.0.3 live
// updater test to prove future v1.0.3 -> v1.0.4 updates detect, download,
// and SHA-256 verify cleanly without touching real releases.

const { createHash } = require("node:crypto");
const { appendFileSync, writeFileSync } = require("node:fs");
const { createServer } = require("node:http");

const portFile = process.argv[2] || "C:/fcode-runtime/update-mock.port";
const hitsFile = process.argv[3] || "C:/fcode-runtime/update-mock.hits.log";
const assetName = "fcode_1.0.4_x64-setup.exe";
const payload = Buffer.from("mock fcode 1.0.4 installer payload\n", "utf8");
const checksum = createHash("sha256").update(payload).digest("hex");

writeFileSync(hitsFile, "", "utf8");

const server = createServer((request, response) => {
  const url = new URL(request.url || "/", "http://127.0.0.1");
  appendFileSync(hitsFile, `${url.pathname}\n`, "utf8");
  const base = `http://127.0.0.1:${server.address().port}`;
  if (url.pathname === "/repos/ftooling/fcode/releases/latest") {
    const body = JSON.stringify({
      tag_name: "v1.0.4",
      name: "fcode v1.0.4",
      html_url: "https://example.invalid/ftooling/fcode/releases/tag/v1.0.4",
      body: "Mock update used to verify the v1.0.3 update pill and checksum flow.",
      assets: [
        {
          name: "SHA256SUMS",
          browser_download_url: `${base}/SHA256SUMS`,
        },
        {
          name: "SHA256SUMS.txt",
          browser_download_url: `${base}/SHA256SUMS.txt`,
        },
        {
          name: assetName,
          browser_download_url: `${base}/${assetName}`,
        },
      ],
    });
    response.writeHead(200, { "content-type": "application/json" });
    response.end(body);
    return;
  }
  if (url.pathname === "/SHA256SUMS" || url.pathname === "/SHA256SUMS.txt") {
    response.writeHead(200, { "content-type": "text/plain" });
    response.end(`${checksum}  ${assetName}\n`);
    return;
  }
  if (url.pathname === `/${assetName}`) {
    response.writeHead(200, {
      "content-type": "application/octet-stream",
      "content-length": String(payload.length),
    });
    response.end(payload);
    return;
  }
  response.writeHead(404, { "content-type": "text/plain" });
  response.end("not found");
});

server.listen(0, "127.0.0.1", () => {
  writeFileSync(portFile, String(server.address().port), "utf8");
  console.log(`mock-update-server listening on ${server.address().port}`);
});
