#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Preview release resolver tests for scripts/install.sh against a local HTTPS
# fixture API. Covers compact and pretty JSON, field order, draft filtering,
# hyphenated prereleases, numeric versus nonnumeric prerelease identifiers,
# rc/beta/preview eligibility, alpha exclusion, promoted final releases on the
# preview channel, and curl failure handling.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
installer="$root/scripts/install.sh"
[ -x "$installer" ] || { echo "TEST_FAIL: installer is not executable: $installer" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || { echo "TEST_FAIL: missing required command: $1" >&2; exit 1; }; }
need curl
need openssl
need python3
need tar
need sha256sum
need uname

work="$(mktemp -d "${TMPDIR:-/tmp}/fcode-install-preview-test.XXXXXX")"
server_pid=""
cleanup() {
  if [ -n "$server_pid" ]; then kill "$server_pid" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

os="$(uname -s | tr '[:upper:]' '[:lower:]')"
case "$os" in
  linux) os="unknown-linux-gnu" ;;
  darwin) os="apple-darwin" ;;
  *) echo "TEST_SKIP: unsupported OS $os" >&2; exit 0 ;;
esac
arch="$(uname -m)"
case "$arch" in
  x86_64 | amd64) arch="x86_64" ;;
  aarch64 | arm64) arch="aarch64" ;;
  *) echo "TEST_SKIP: unsupported arch $arch" >&2; exit 0 ;;
esac

fixture="$work/fixture"
mkdir -p "$fixture"

make_release() {
  local version="$1"
  local dir="$fixture/releases/download/v${version}"
  local asset="fcode-v${version}-${arch}-${os}.tar.gz"
  local stage="$work/stage-${version}"
  mkdir -p "$dir" "$stage/fcode-test/bin"
  for binary in fcode fcode-daemon fcode-tui fcode-mcp; do
    cat >"$stage/fcode-test/bin/$binary" <<INNER
#!/usr/bin/env bash
printf 'fcode ${version} (fixture)\n'
INNER
    chmod +x "$stage/fcode-test/bin/$binary"
  done
  tar -C "$stage" -czf "$dir/$asset" fcode-test
  local hash
  hash="$(sha256sum "$dir/$asset" | awk '{print $1}')"
  printf '%s  %s\n' "$hash" "$asset" >"$dir/SHA256SUMS.txt"
}

for version in \
  1.2.0-rc.2 \
  1.2.0-rc.3 \
  1.2.0 \
  1.2.0-rc.foo-a \
  1.2.0-rc.foo-b \
  1.2.0-rc.9 \
  1.2.0-rc.1a \
  1.3.0-preview.1 \
  1.3.0-preview.9007199254740992 \
  1.3.0-preview.9007199254740993 \
  1.3.0-alpha.1; do
  make_release "$version"
done

cat >"$work/openssl.cnf" <<'CERT_EOF'
[req]
distinguished_name = dn
x509_extensions = v3
prompt = no
[dn]
CN = localhost
[v3]
subjectAltName = DNS:localhost, IP:127.0.0.1
basicConstraints = CA:TRUE
CERT_EOF
openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout "$work/key.pem" -out "$work/cert.pem" -days 1 \
  -config "$work/openssl.cnf" >/dev/null 2>&1

cat >"$work/server.py" <<'PYEOF'
import functools
import http.server
import os
import ssl
import sys

root, cert, key = sys.argv[1:4]

class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/repos/ftooling/fcode/releases":
            if os.path.exists(os.path.join(root, "api-fail")):
                self.send_response(500)
                self.end_headers()
                self.wfile.write(b"fixture api failure")
                return
            with open(os.path.join(root, "api.json"), "rb") as handle:
                body = handle.read()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        super().do_GET()

handler = functools.partial(Handler, directory=root)
httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(certfile=cert, keyfile=key)
httpd.socket = context.wrap_socket(httpd.socket, server_side=True)
print(httpd.server_address[1], flush=True)
httpd.serve_forever()
PYEOF

python3 "$work/server.py" "$fixture" "$work/cert.pem" "$work/key.pem" >"$work/port" 2>"$work/server.err" &
server_pid=$!
for _ in $(seq 1 100); do
  [ -s "$work/port" ] && break
  sleep 0.05
done
[ -s "$work/port" ] || { echo "TEST_FAIL: local HTTPS fixture did not start" >&2; cat "$work/server.err" >&2; exit 1; }
port="$(head -n1 "$work/port")"
base="https://127.0.0.1:${port}/releases/download"
api="https://127.0.0.1:${port}"

failures=0
fail() { echo "TEST_FAIL: $*" >&2; failures=$((failures + 1)); }

run_install() {
  local label="$1" json="$2"
  rm -f "$fixture/api-fail"
  printf '%s' "$json" >"$fixture/api.json"
  local prefix="$work/prefix-$label"
  local out="$work/$label.out" err="$work/$label.err"
  local status=0
  FCODE_CHANNEL=preview FCODE_PREFIX="$prefix" FCODE_NO_PATH=1 \
    FCODE_RELEASE_BASE="$base" FCODE_API_BASE="$api" \
    CURL_CA_BUNDLE="$work/cert.pem" SSL_CERT_FILE="$work/cert.pem" \
    NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" \
    bash "$installer" >"$out" 2>"$err" || status=$?
  if [ "$status" -ne 0 ]; then
    fail "$label installer exited $status"
    cat "$out" "$err" >&2
  else
    printf '%s\n' "$status" >"$work/$label.status"
  fi
}

expect_resolved() {
  local label="$1" json="$2" expected="$3"
  run_install "$label" "$json"
  local out="$work/$label.out"
  if [ -f "$work/$label.status" ] && grep -qF "resolved preview ${expected}" "$out" && grep -qF "fcode ${expected} (fixture)" "$out"; then
    echo "PASS: $label -> $expected"
  else
    fail "$label did not resolve and install $expected"
    cat "$out" "$work/$label.err" >&2
  fi
  rm -f "$work/$label.status"
}

expect_resolved "compact-draft-order" \
  '[{"draft":false,"tag_name":"v1.2.0-rc.2","prerelease":true},{"draft":true,"tag_name":"v1.2.0-rc.3","prerelease":true}]' \
  "1.2.0-rc.2"

expect_resolved "draft-before-tag-name" \
  '[{"draft":false,"tag_name":"v1.2.0-rc.2"},{"draft":true,"tag_name":"v1.2.0-rc.3"}]' \
  "1.2.0-rc.2"

expect_resolved "draft-after-tag-name" \
  '[{"tag_name":"v1.2.0-rc.2","draft":false},{"tag_name":"v1.2.0-rc.3","draft":true}]' \
  "1.2.0-rc.2"

expect_resolved "pretty-json-with-nested-objects" \
  '[
    {
      "tag_name": "v1.2.0-rc.2",
      "draft": false,
      "body": "text with { braces } and \"escaped\" quotes",
      "author": {"login": "fixture"},
      "assets": [{"name": "a"}]
    },
    {
      "draft": true,
      "tag_name": "v1.2.0-rc.3",
      "assets": []
    }
  ]' \
  "1.2.0-rc.2"

expect_resolved "hyphenated-prerelease" \
  '[{"tag_name":"v1.2.0-rc.foo-a","draft":false},{"tag_name":"v1.2.0-rc.foo-b","draft":false}]' \
  "1.2.0-rc.foo-b"

expect_resolved "numeric-below-nonnumeric" \
  '[{"tag_name":"v1.2.0-rc.9","draft":false},{"tag_name":"v1.2.0-rc.1a","draft":false}]' \
  "1.2.0-rc.1a"

expect_resolved "final-beats-older-rc" \
  '[{"tag_name":"v1.2.0-rc.3","draft":false},{"tag_name":"v1.2.0","draft":false}]' \
  "1.2.0"

expect_resolved "final-first-beats-older-rc" \
  '[{"tag_name":"v1.2.0","draft":false},{"tag_name":"v1.2.0-rc.3","draft":false}]' \
  "1.2.0"

expect_resolved "preview-prerelease-accepted" \
  '[{"tag_name":"v1.2.0","draft":false},{"tag_name":"v1.3.0-preview.1","draft":false}]' \
  "1.3.0-preview.1"

expect_resolved "alpha-prerelease-excluded" \
  '[{"tag_name":"v1.2.0","draft":false},{"tag_name":"v1.3.0-alpha.1","draft":false}]' \
  "1.2.0"

expect_resolved "large-numeric-preview-identifier" \
  '[{"tag_name":"v1.3.0-preview.9007199254740992","draft":false},{"tag_name":"v1.3.0-preview.9007199254740993","draft":false}]' \
  "1.3.0-preview.9007199254740993"

printf '%s' '[]' >"$fixture/api.json"
: >"$fixture/api-fail"
status=0
FCODE_CHANNEL=preview FCODE_PREFIX="$work/prefix-curl-fail" FCODE_NO_PATH=1 \
  FCODE_RELEASE_BASE="$base" FCODE_API_BASE="$api" \
  CURL_CA_BUNDLE="$work/cert.pem" SSL_CERT_FILE="$work/cert.pem" \
  NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" \
  bash "$installer" >"$work/curl-fail.out" 2>"$work/curl-fail.err" || status=$?
if [ "$status" -eq 1 ] && grep -qF "cannot resolve the latest preview release" "$work/curl-fail.err"; then
  echo "PASS: curl-failure-exit-code"
else
  fail "curl failure expected clean exit 1, got $status"
  cat "$work/curl-fail.out" "$work/curl-fail.err" >&2
fi

if [ "$failures" -ne 0 ]; then
  echo "INSTALL_SH_TESTS_FAILED: $failures failure(s)" >&2
  exit 1
fi
echo "INSTALL_SH_TESTS_OK"
