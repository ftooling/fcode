#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Linux PTY probe for terminal agents. Measures the time from process launch
# until a typed probe without Enter is echoed on screen, and samples the
# process-tree proportional set size (PSS) one second after that echo. Each run
# uses an isolated temporary HOME and workspace. A tool that never reaches a
# terminal input loop without an account is reported as not measured with its
# reason instead of a guessed timing.

from __future__ import annotations

import argparse
import errno
import json
import os
import pty
import re
import select
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import termios
import time
import urllib.error
import urllib.request
from pathlib import Path

PROBE = "fzp47"
DEFAULT_TIMEOUT_S = 10.0
SETTLE_S = 1.0
ANSI_RE = re.compile(
    r"\x1B(?:[@-Z\\-_]|\[[0-?]*[ -/]*[@-~]|\][^\x1b\x07]*(?:\x07|\x1b\\))"
)
TOOL_COMMANDS: dict[str, list[str] | None] = {
    "fcode": ["fcode"],
    "opencode": ["opencode"],
    "claude": ["claude"],
    "codex": ["codex"],
    "gemini": ["gemini"],
    "aider": ["aider"],
    "jcode": ["jcode", "--no-update", "--no-selfdev"],
    "dsh": None,
    "goose": ["goose"],
    "crush": ["crush"],
    "pi": ["pi", "--no-session", "--no-approve"],
}
SKIP_REASONS = {
    "dsh": "web-first developer preview; no shipped terminal TUI profile",
    "claude": "interactive session requires an Anthropic account or API key",
    "codex": "interactive session requires ChatGPT sign-in or an OpenAI API key",
    "gemini": "interactive session requires Google authentication or an API key",
    "goose": "interactive session requires a configured provider and credentials",
    "crush": "interactive session requires a provider key or sign-in",
    "aider": "interactive session requires a configured model and API key",
}


def reply_queries(master_fd: int, buffer: bytes) -> bytes:
    replies = [
        (b"\x1b[6n", b"\x1b[1;1R"),
        (b"\x1b[c", b"\x1b[?62;c"),
        (b"\x1b]10;?\x1b\\", b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\"),
        (b"\x1b]11;?\x1b\\", b"\x1b]11;rgb:0000/0000/0000\x1b\\"),
        (b"\x1b]10;?\x07", b"\x1b]10;rgb:ffff/ffff/ffff\x07"),
        (b"\x1b]11;?\x07", b"\x1b]11;rgb:0000/0000/0000\x07"),
        (b"\x1b]4;0;?\x07", b"\x1b]4;0;rgb:0000/0000/0000\x07"),
        (b"\x1b[14t", b"\x1b[4;600;800t"),
        (b"\x1b[16t", b"\x1b[6;16;8t"),
        (b"\x1b[18t", b"\x1b[8;24;80t"),
        (b"\x1b[?1016$p", b"\x1b[?1016;1$y"),
        (b"\x1b[?2027$p", b"\x1b[?2027;1$y"),
        (b"\x1b[?2031$p", b"\x1b[?2031;1$y"),
        (b"\x1b[?1004$p", b"\x1b[?1004;1$y"),
        (b"\x1b[?2004$p", b"\x1b[?2004;1$y"),
        (b"\x1b[?2026$p", b"\x1b[?2026;1$y"),
    ]
    changed = True
    while changed:
        changed = False
        for query, response in replies:
            if query in buffer:
                try:
                    os.write(master_fd, response)
                except OSError:
                    return buffer
                buffer = buffer.replace(query, b"")
                changed = True
    return buffer


def strip_ansi(text: str) -> str:
    return ANSI_RE.sub("", text).replace("\r", "\n")


def first_meaningful_line(text: str) -> str | None:
    for raw_line in text.splitlines():
        line = " ".join(raw_line.split())
        if not line:
            continue
        alnum_count = sum(ch.isalnum() for ch in line)
        if alnum_count >= 3 and len(line) >= 4:
            return line[:160]
    return None


def iter_proc_stat() -> dict[int, tuple[int, int]]:
    out: dict[int, tuple[int, int]] = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
        except OSError:
            continue
        close = stat.rfind(")")
        if close < 0:
            continue
        fields = stat[close + 2 :].split()
        if len(fields) < 3:
            continue
        try:
            out[int(entry.name)] = (int(fields[1]), int(fields[2]))
        except ValueError:
            continue
    return out


def reserve_loopback_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def fcode_daemon_pid(home: Path) -> int | None:
    pid_file = home / ".local" / "share" / "fcode" / "daemon.pid"
    try:
        raw = pid_file.read_text().strip()
    except OSError:
        return None
    if not raw.isdigit():
        return None
    pid = int(raw)
    if pid <= 1:
        return None
    try:
        os.kill(pid, 0)
    except OSError as exc:
        if exc.errno == errno.ESRCH:
            return None
    return pid


def stop_fcode_daemon(port: int | None, home: Path) -> None:
    if port is None:
        return
    pid = fcode_daemon_pid(home)
    if pid is not None:
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass
        deadline = time.time() + 2.0
        while time.time() < deadline:
            try:
                os.kill(pid, 0)
            except OSError:
                break
            time.sleep(0.05)
        else:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        return
    url = f"http://127.0.0.1:{port}/api/v1/shutdown"
    request = urllib.request.Request(url, data=b"{}", method="POST")
    request.add_header("content-type", "application/json")
    try:
        with urllib.request.urlopen(request, timeout=0.5):
            pass
    except (urllib.error.URLError, TimeoutError, OSError):
        return


def tree_pids(root_pid: int, pgid: int) -> set[int]:
    proc_map = iter_proc_stat()
    children: dict[int, list[int]] = {}
    for pid, (ppid, _pgid) in proc_map.items():
        children.setdefault(ppid, []).append(pid)
    seen: set[int] = set()
    stack = [root_pid]
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        stack.extend(children.get(pid, []))
    seen.update(pid for pid, (_ppid, group) in proc_map.items() if group == pgid)
    return seen


def read_pss_bytes(pid: int) -> int | None:
    try:
        lines = Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()
    except OSError:
        return None
    for line in lines:
        if line.startswith("Pss:"):
            try:
                return int(line.split()[1]) * 1024
            except (IndexError, ValueError):
                return None
    return None


def pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return False
    close = stat.rfind(")")
    if close < 0:
        return True
    fields = stat[close + 2 :].split()
    return not (len(fields) >= 1 and fields[0] == "Z")


def sum_tree_pss(root_pid: int, pgid: int) -> int | None:
    total = 0
    for pid in sorted(tree_pids(root_pid, pgid)):
        value = read_pss_bytes(pid)
        if value is None:
            # A process that exited between the tree scan and the read is
            # skipped; a live process without readable smaps_rollup makes
            # the whole run unavailable instead of reporting a fake zero.
            if pid_alive(pid):
                return None
            continue
        total += value
    return total


def stop_tree(
    root_pid: int,
    pgid: int,
    proc: subprocess.Popen[bytes],
    fcode_http_port: int | None = None,
    home: Path | None = None,
) -> None:
    for sig in (signal.SIGTERM, signal.SIGKILL):
        pids = tree_pids(root_pid, pgid)
        if proc.poll() is not None:
            pids.add(root_pid)
        alive = []
        for pid in pids:
            if pid <= 1 or pid == os.getpid():
                continue
            try:
                os.kill(pid, sig)
                alive.append(pid)
            except ProcessLookupError:
                pass
            except PermissionError:
                pass
        if sig == signal.SIGTERM:
            deadline = time.time() + 0.5
            while time.time() < deadline and proc.poll() is None:
                time.sleep(0.05)
        elif alive:
            time.sleep(0.05)
    if fcode_http_port is not None and home is not None:
        stop_fcode_daemon(fcode_http_port, home)


def run_once(
    argv: list[str], timeout_s: float, settle_s: float
) -> tuple[dict[str, object], tempfile.TemporaryDirectory[str]]:
    temp = tempfile.TemporaryDirectory(prefix="fcode-bench-interactive-")
    root = Path(temp.name)
    home = root / "home"
    workspace = root / "workspace"
    (home / ".config").mkdir(parents=True)
    (home / ".local" / "share").mkdir(parents=True)
    (home / ".local" / "state").mkdir(parents=True)
    workspace.mkdir()
    env = os.environ.copy()
    env.update(
        {
            "HOME": str(home),
            "USERPROFILE": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_STATE_HOME": str(home / ".local" / "state"),
            "FCODE_DATA_DIR": str(home / ".local" / "share" / "fcode"),
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "DO_NOT_TRACK": "1",
            "FCODE_NO_UPDATE_CHECK": "1",
            "FCODE_TELEMETRY": "0",
            "JCODE_NO_TELEMETRY": "1",
            "JCODE_MEMORY_ENABLED": "0",
        }
    )
    fcode_http_port: int | None = None
    is_fcode = bool(argv) and Path(argv[0]).name == "fcode"
    if is_fcode:
        env.pop("FCODE_DAEMON_URL", None)
        fcode_http_port = reserve_loopback_port()
        env["FCODE_HTTP_PORT"] = str(fcode_http_port)
    master_fd, slave_fd = pty.openpty()
    termios.tcsetwinsize(slave_fd, (24, 80))
    attrs = termios.tcgetattr(slave_fd)
    attrs[3] &= ~termios.ECHO
    termios.tcsetattr(slave_fd, termios.TCSANOW, attrs)
    try:
        proc = subprocess.Popen(
            argv,
            cwd=str(workspace),
            env=env,
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=slave_fd,
            start_new_session=True,
        )
    except OSError as exc:
        os.close(master_fd)
        os.close(slave_fd)
        temp.cleanup()
        return {"status": "not_measured", "reason": f"launch failed: {exc}"}, temp
    os.close(slave_fd)
    os.set_blocking(master_fd, False)
    try:
        pgid = os.getpgid(proc.pid)
    except ProcessLookupError:
        pgid = proc.pid
    start = time.perf_counter()
    buf = b""
    ready = False
    probe_sent = False
    echo_ms: float | None = None
    exit_code: int | None = None
    reason = ""
    try:
        while time.perf_counter() - start < timeout_s:
            rlist, _, _ = select.select([master_fd], [], [], 0.05)
            chunk = b""
            if rlist:
                try:
                    chunk = os.read(master_fd, 65536)
                except (BlockingIOError, OSError):
                    chunk = b""
            if chunk:
                buf += chunk
                buf = reply_queries(master_fd, buf)
                plain = strip_ansi(buf.decode("utf-8", "replace"))
                if not ready and first_meaningful_line(plain):
                    ready = True
                if ready and not probe_sent:
                    try:
                        os.write(master_fd, PROBE.encode())
                        probe_sent = True
                    except OSError:
                        break
                if probe_sent and PROBE in plain:
                    echo_ms = (time.perf_counter() - start) * 1000.0
                    break
            if proc.poll() is not None:
                exit_code = proc.returncode
                break
        if echo_ms is None:
            if exit_code is None:
                exit_code = proc.poll()
            if exit_code is not None:
                reason = f"exited with status {exit_code} before first input"
            elif not ready:
                reason = "no meaningful terminal screen before timeout"
            elif not probe_sent:
                reason = "probe was not sent before timeout"
            else:
                reason = "typed probe was not echoed before timeout"
            return {
                "status": "not_measured",
                "reason": reason,
                "exit_code": exit_code,
            }, temp
        time.sleep(settle_s)
        if proc.poll() is not None:
            return {
                "status": "not_measured",
                "reason": f"exited with status {proc.returncode} after first input",
                "exit_code": proc.returncode,
            }, temp
        idle_pss = sum_tree_pss(proc.pid, pgid)
        if idle_pss is None:
            return {
                "status": "not_measured",
                "reason": "PSS unavailable for a live process in the tree",
            }, temp
        return {
            "status": "measured",
            "time_to_first_input_ms": echo_ms,
            "idle_pss_bytes": idle_pss,
        }, temp
    finally:
        try:
            os.close(master_fd)
        except OSError:
            pass
        stop_tree(proc.pid, pgid, proc, fcode_http_port, home)
        try:
            proc.wait(timeout=1)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=1)
        temp.cleanup()


def measure_tool(tool: str, runs: int, timeout_s: float) -> dict[str, object]:
    if tool not in TOOL_COMMANDS:
        return {"status": "not_measured", "tool": tool, "reason": "unknown tool"}
    command = TOOL_COMMANDS[tool]
    if tool in SKIP_REASONS:
        return {
            "status": "not_measured",
            "tool": tool,
            "reason": SKIP_REASONS[tool],
        }
    if command is None:
        return {
            "status": "not_measured",
            "tool": tool,
            "reason": "no terminal TUI command",
        }
    binary = shutil.which(command[0])
    if not binary:
        return {
            "status": "not_measured",
            "tool": tool,
            "reason": f"{command[0]} is not installed",
        }
    argv = [binary, *command[1:]]
    time_samples: list[float] = []
    pss_samples: list[int] = []
    for index in range(runs):
        result, temp = run_once(argv, timeout_s, SETTLE_S)
        temp.cleanup()
        if result["status"] != "measured":
            result["tool"] = tool
            result["attempted_runs"] = index + 1
            return result
        time_samples.append(float(result["time_to_first_input_ms"]))
        pss_samples.append(int(result["idle_pss_bytes"]))
    return {
        "status": "measured",
        "tool": tool,
        "runs": runs,
        "time_to_first_input_ms": statistics.median(time_samples),
        "samples_time_ms": [round(value, 2) for value in time_samples],
        "idle_pss_bytes": int(statistics.median(pss_samples)),
        "samples_idle_pss_bytes": pss_samples,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tool", required=True)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT_S)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    try:
        result = measure_tool(args.tool, args.runs, args.timeout)
    except Exception as exc:  # noqa: BLE001
        result = {
            "status": "not_measured",
            "tool": args.tool,
            "reason": f"probe failed: {type(exc).__name__}: {exc}",
        }
    print(json.dumps(result, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    sys.exit(main())
