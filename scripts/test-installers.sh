#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# End-to-end checksum parser tests for scripts/install.sh against a local
# HTTPS fixture release. Covers legacy ./asset entries, bare asset entries,
# binary-mode *./asset and *asset entries, missing entries, and tampered
# checksums.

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

work="$(mktemp -d "${TMPDIR:-/tmp}/fcode-install-test.XXXXXX")"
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

version="9.9.9"
asset="fcode-v${version}-${arch}-${os}.tar.gz"
release_dir="$work/fixture/releases/download/v${version}"
mkdir -p "$release_dir" "$work/archive/fcode-test/bin"

for binary in fcode fcode-daemon fcode-tui fcode-mcp; do
  cat >"$work/archive/fcode-test/bin/$binary" <<'EOF'
#!/usr/bin/env bash
printf 'fcode 9.9.9 (fixture)\n'
EOF
  chmod +x "$work/archive/fcode-test/bin/$binary"
done
tar -C "$work/archive" -czf "$release_dir/$asset" fcode-test
hash="$(sha256sum "$release_dir/$asset" | awk '{print $1}')"

cat >"$work/openssl.cnf" <<'EOF'
[req]
distinguished_name = dn
x509_extensions = v3
prompt = no
[dn]
CN = localhost
[v3]
subjectAltName = DNS:localhost, IP:127.0.0.1
basicConstraints = CA:TRUE
EOF
openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout "$work/key.pem" -out "$work/cert.pem" -days 1 \
  -config "$work/openssl.cnf" >/dev/null 2>&1

cat >"$work/server.py" <<'PYEOF'
import functools
import http.server
import ssl
import sys

root, cert, key = sys.argv[1:4]

class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

handler = functools.partial(Handler, directory=root)
httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(certfile=cert, keyfile=key)
httpd.socket = context.wrap_socket(httpd.socket, server_side=True)
print(httpd.server_address[1], flush=True)
httpd.serve_forever()
PYEOF

python3 "$work/server.py" "$work/fixture" "$work/cert.pem" "$work/key.pem" >"$work/port" 2>"$work/server.err" &
server_pid=$!
for _ in $(seq 1 100); do
  [ -s "$work/port" ] && break
  sleep 0.05
done
[ -s "$work/port" ] || { echo "TEST_FAIL: local HTTPS fixture did not start" >&2; cat "$work/server.err" >&2; exit 1; }
port="$(head -n1 "$work/port")"
base="https://127.0.0.1:${port}/releases/download"

failures=0
fail() { echo "TEST_FAIL: $*" >&2; failures=$((failures + 1)); }

run_case() {
  local label="$1" sums="$2"
  local prefix="$work/prefix-$label"
  printf '%s' "$sums" >"$release_dir/SHA256SUMS.txt"
  local out="$work/$label.out" err="$work/$label.err"
  if FCODE_VERSION="$version" FCODE_PREFIX="$prefix" FCODE_NO_PATH=1 \
    FCODE_RELEASE_BASE="$base" CURL_CA_BUNDLE="$work/cert.pem" SSL_CERT_FILE="$work/cert.pem" \
    NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" \
    bash "$installer" >"$out" 2>"$err"; then
    if grep -qF "checksum verified" "$out" && grep -qF "9.9.9" "$out"; then
      echo "PASS: $label"
    else
      fail "$label installed without the expected verification output"
      cat "$out" "$err" >&2
    fi
  else
    fail "$label installer exited non-zero"
    cat "$out" "$err" >&2
  fi
}

zero_hash="0000000000000000000000000000000000000000000000000000000000000000"
decoy="${zero_hash}  other-${asset}"
run_case "dot-slash" "${hash}  ./${asset}"$'\n'"${decoy}"$'\n'
run_case "bare" "${decoy}"$'\n'"${hash}  ${asset}"$'\n'
run_case "star-dot-slash" "${hash}  *./${asset}"$'\n'
run_case "star-bare" "${hash}  *${asset}"$'\n'

# Missing entry must fail with a clear, actionable message.
printf '%s\n' "${decoy}" >"$release_dir/SHA256SUMS.txt"
if FCODE_VERSION="$version" FCODE_PREFIX="$work/prefix-missing" FCODE_NO_PATH=1 \
  FCODE_RELEASE_BASE="$base" CURL_CA_BUNDLE="$work/cert.pem" SSL_CERT_FILE="$work/cert.pem" \
  NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" \
  bash "$installer" >"$work/missing.out" 2>"$work/missing.err"; then
  fail "missing entry was accepted"
else
  if grep -qF "checksum for ${asset} is missing" "$work/missing.err" \
    && grep -qF "checked filename, ./filename, *filename, and *./filename" "$work/missing.err" \
    && ! grep -qF "other-${asset}" "$work/missing.err"; then
    echo "PASS: missing-entry"
  else
    fail "missing entry diagnostics were incomplete"
    cat "$work/missing.err" >&2
  fi
fi

# Tampered checksum must be rejected with a mismatch diagnostic.
printf '%s  %s\n' "$zero_hash" "$asset" >"$release_dir/SHA256SUMS.txt"
if FCODE_VERSION="$version" FCODE_PREFIX="$work/prefix-tampered" FCODE_NO_PATH=1 \
  FCODE_RELEASE_BASE="$base" CURL_CA_BUNDLE="$work/cert.pem" SSL_CERT_FILE="$work/cert.pem" \
  NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" \
  bash "$installer" >"$work/tampered.out" 2>"$work/tampered.err"; then
  fail "tampered checksum was accepted"
else
  if grep -qF "checksum mismatch for ${asset}" "$work/tampered.err" \
    && grep -qF "expected 0000000000000000000000000000000000000000000000000000000000000000" "$work/tampered.err"; then
    echo "PASS: tampered-checksum"
  else
    fail "tampered checksum diagnostics were incomplete"
    cat "$work/tampered.err" >&2
  fi
fi

# Malformed digest must be reported distinctly from a missing entry.
printf '%s  %s\n' "not-a-sha256" "$asset" >"$release_dir/SHA256SUMS.txt"
if FCODE_VERSION="$version" FCODE_PREFIX="$work/prefix-malformed" FCODE_NO_PATH=1 \
  FCODE_RELEASE_BASE="$base" CURL_CA_BUNDLE="$work/cert.pem" SSL_CERT_FILE="$work/cert.pem" \
  NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" \
  bash "$installer" >"$work/malformed.out" 2>"$work/malformed.err"; then
  fail "malformed checksum was accepted"
else
  if grep -qF "checksum entry for ${asset} is malformed" "$work/malformed.err"; then
    echo "PASS: malformed-checksum"
  else
    fail "malformed checksum diagnostics were incomplete"
    cat "$work/malformed.err" >&2
  fi
fi

# A malformed entry followed by a valid duplicate must still fail closed.
printf '%s  %s\n%s  %s\n' "not-a-sha256" "$asset" "$hash" "$asset" >"$release_dir/SHA256SUMS.txt"
if FCODE_VERSION="$version" FCODE_PREFIX="$work/prefix-malformed-duplicate" FCODE_NO_PATH=1 \
  FCODE_RELEASE_BASE="$base" CURL_CA_BUNDLE="$work/cert.pem" SSL_CERT_FILE="$work/cert.pem" \
  NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" \
  bash "$installer" >"$work/malformed-dup.out" 2>"$work/malformed-dup.err"; then
  fail "malformed duplicate checksum was accepted"
else
  if grep -qF "checksum entry for ${asset} is malformed" "$work/malformed-dup.err"; then
    echo "PASS: malformed-duplicate-checksum"
  else
    fail "malformed duplicate checksum diagnostics were incomplete"
    cat "$work/malformed-dup.err" >&2
  fi
fi

# Conflicting duplicate digests must fail closed.
printf '%s  %s\n%s  %s\n' "$hash" "$asset" "$zero_hash" "$asset" >"$release_dir/SHA256SUMS.txt"
if FCODE_VERSION="$version" FCODE_PREFIX="$work/prefix-conflict" FCODE_NO_PATH=1 \
  FCODE_RELEASE_BASE="$base" CURL_CA_BUNDLE="$work/cert.pem" SSL_CERT_FILE="$work/cert.pem" \
  NO_PROXY="127.0.0.1,localhost" no_proxy="127.0.0.1,localhost" \
  bash "$installer" >"$work/conflict.out" 2>"$work/conflict.err"; then
  fail "conflicting checksum entries were accepted"
else
  if grep -qF "conflicting checksum entries for ${asset}" "$work/conflict.err"; then
    echo "PASS: conflicting-checksum"
  else
    fail "conflicting checksum diagnostics were incomplete"
    cat "$work/conflict.err" >&2
  fi
fi

if [ "$failures" -ne 0 ]; then
  echo "INSTALLER_TESTS_FAILED: $failures failure(s)" >&2
  exit 1
fi
echo "INSTALLER_TESTS_OK"
