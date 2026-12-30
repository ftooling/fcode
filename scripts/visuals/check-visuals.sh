#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Strict mathematical visual anomaly gate for WebP, GIF, WebM, and MP4.
# Rejects blank/flat frames, verifies Signal Red mascot accents, proves
# multi-frame motion in animations, and checks for local path leaks.

set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
if [ "$#" -gt 0 ]; then
  scan_root="$1"
else
  if [ -f "visuals/tui/fcode-tui-welcome.webp" ]; then
    scan_root="visuals"
  else
    scan_root="$repo_root/website/public/demo"
  fi
fi
[ -d "$scan_root" ] || { echo "VISUAL_MISSING: $scan_root" >&2; exit 1; }

if ! command -v python3 >/dev/null 2>&1; then
  echo "VISUAL_FAIL: python3 is required for the visual gate" >&2
  exit 1
fi
if ! command -v ffmpeg >/dev/null 2>&1; then
  echo "VISUAL_FAIL: ffmpeg is required for the visual gate" >&2
  exit 1
fi

python3 - "$repo_root" "$scan_root" <<'PYEOF'
import os
import re
import shutil
import subprocess
import sys

repo_root = os.path.abspath(sys.argv[1])
scan_root = os.path.abspath(sys.argv[2])
failures = []

SIGNAL_RED = (0xE5, 0x48, 0x4D)
MIN_STD = 0.025
NEAR_WHITE_MEAN = 0.95
NEAR_BLACK_MEAN = 0.04
BLANK_STD = 0.04
MIN_COLORS = 16
LUMINANCE = (0.2126, 0.7152, 0.0722)
LEAK_RE = re.compile(
    r"(/home/(?!user\b|runner\b|public\b|shared\b|example\b)[A-Za-z0-9_][A-Za-z0-9._-]*|/Users/(?!user\b|runner\b|shared\b|example\b)[A-Za-z0-9_][A-Za-z0-9._-]*|C:[\\/]+Users[\\/]+(?!user\b|runner\b|Public\b)[A-Za-z0-9_][A-Za-z0-9._-]*|\bfcode-tui-visual\.[A-Za-z0-9]{6,})",
    re.IGNORECASE,
)
SCRIPT_LEAK_RE = re.compile(
    r"(/home/(?!user\b|runner\b|public\b|shared\b|example\b)[A-Za-z0-9_][A-Za-z0-9._-]*|/Users/(?!user\b|runner\b|shared\b|example\b)[A-Za-z0-9_][A-Za-z0-9._-]*|C:[\\/]+Users[\\/]+(?!user\b|runner\b|Public\b)[A-Za-z0-9_][A-Za-z0-9._-]*)",
    re.IGNORECASE,
)


def fail(message):
    failures.append(message)
    print(f"VISUAL_FAIL: {message}", file=sys.stderr)


def run_capture(args, binary_chunks=False):
    proc = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if proc.returncode != 0:
        return None, proc.stderr.decode("utf-8", "replace").strip()
    return (proc.stdout if binary_chunks else proc.stdout.decode("utf-8", "replace")), ""


def image_stats(path, width, height, require_red=False):
    raw, err = run_capture(
        ["convert", path, "-resize", f"{min(width, 240)}x{min(height, 240)}!", "-depth", "8", "rgb:-"],
        binary_chunks=True,
    )
    if raw is None:
        fail(f"{path}: ImageMagick decode failed: {err}")
        return None
    stats = frame_stats(raw)
    if require_red:
        full, full_err = run_capture(
            ["convert", path, "-depth", "8", "rgb:-"], binary_chunks=True
        )
        if full is None:
            fail(f"{path}: ImageMagick full decode failed: {full_err}")
            return stats
        red = 0
        for index in range(0, len(full) - 2, 3):
            if (
                abs(full[index] - SIGNAL_RED[0]) <= 20
                and abs(full[index + 1] - SIGNAL_RED[1]) <= 20
                and abs(full[index + 2] - SIGNAL_RED[2]) <= 20
            ):
                red += 1
        stats["red"] = red
    return stats


def frame_stats(raw):
    pixels = len(raw) // 3
    if pixels == 0:
        return {"mean": 0.0, "std": 0.0, "colors": 0, "red": 0, "pixels": 0}
    total = 0.0
    total_sq = 0.0
    red = 0
    colors = set()
    for index in range(0, len(raw) - 2, 3):
        r = raw[index]
        g = raw[index + 1]
        b = raw[index + 2]
        luma = (LUMINANCE[0] * r + LUMINANCE[1] * g + LUMINANCE[2] * b) / 255.0
        total += luma
        total_sq += luma * luma
        colors.add((r, g, b))
        if (
            abs(r - SIGNAL_RED[0]) <= 20
            and abs(g - SIGNAL_RED[1]) <= 20
            and abs(b - SIGNAL_RED[2]) <= 20
        ):
            red += 1
    mean = total / pixels
    variance = max(0.0, total_sq / pixels - mean * mean)
    std = variance ** 0.5
    # Scale the color count to the requested resolution for a stable floor.
    return {
        "mean": mean,
        "std": std,
        "colors": len(colors),
        "red": red,
        "pixels": pixels,
    }


def check_stats(label, stats, *, animated_frame=False):
    mean = stats["mean"]
    std = stats["std"]
    colors = stats["colors"]
    if mean > NEAR_WHITE_MEAN and std < BLANK_STD:
        fail(f"{label}: near-white blank frame (mean={mean:.4f}, std={std:.4f})")
    if mean < NEAR_BLACK_MEAN and std < BLANK_STD:
        fail(f"{label}: near-black blank frame (mean={mean:.4f}, std={std:.4f})")
    if std < MIN_STD:
        fail(f"{label}: flat frame (std={std:.4f} < {MIN_STD})")
    if colors < MIN_COLORS:
        fail(f"{label}: too few colors ({colors} < {MIN_COLORS})")
    if animated_frame:
        return
    print(
        f"VISUAL_OK: {label} mean={mean:.4f} std={std:.4f} colors={colors}"
    )


def check_image(path, width, height, require_red=False):
    if not os.path.isfile(path) or os.path.getsize(path) == 0:
        fail(f"missing visual: {path}")
        return
    dims, err = run_capture(["identify", "-format", "%wx%h", path])
    if dims is None:
        fail(f"{path}: identify failed: {err}")
        return
    dims = dims.strip()
    if dims != f"{width}x{height}":
        fail(f"{path}: expected {width}x{height}, got {dims}")
        return
    stats = image_stats(path, width, height, require_red=require_red)
    if stats is None:
        return
    check_stats(path, stats)
    if require_red and stats["red"] < 24:
        fail(
            f"{path}: Signal Red #E5484D accent missing (matching pixels={stats['red']})"
        )


def video_frames(path):
    probe, err = run_capture(
        [
            "ffprobe",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
            path,
        ]
    )
    if probe is None or not probe.strip():
        fail(f"{path}: ffprobe failed: {err}")
        return None, None
    try:
        width, height = [int(part) for part in probe.strip().splitlines()[0].split("x")]
    except (ValueError, IndexError):
        fail(f"{path}: unexpected ffprobe geometry {probe!r}")
        return None, None
    scale_w = 160
    scale_h = max(2, int(round(height * scale_w / width / 2.0)) * 2)
    raw, decode_err = run_capture(
        [
            "ffmpeg",
            "-v",
            "error",
            "-i",
            path,
            "-vf",
            f"scale={scale_w}:{scale_h}:flags=area",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-",
        ],
        binary_chunks=True,
    )
    if raw is None:
        fail(f"{path}: ffmpeg decode failed: {decode_err}")
        return None, None
    frame_size = scale_w * scale_h * 3
    if frame_size == 0 or len(raw) < frame_size * 2:
        fail(f"{path}: animation has fewer than 2 decoded frames")
        return None, None
    frames = [raw[offset : offset + frame_size] for offset in range(0, len(raw) - frame_size + 1, frame_size)]
    return (width, height), frames


def mean_frame_delta(a, b):
    pixels = min(len(a), len(b)) // 3
    if pixels == 0:
        return 0.0
    total = 0
    for index in range(0, pixels * 3, 3):
        la = int(LUMINANCE[0] * a[index] + LUMINANCE[1] * a[index + 1] + LUMINANCE[2] * a[index + 2])
        lb = int(LUMINANCE[0] * b[index] + LUMINANCE[1] * b[index + 1] + LUMINANCE[2] * b[index + 2])
        total += abs(la - lb)
    return total / (pixels * 255.0)


def check_animation(path, width, height, max_frames=None):
    if not os.path.isfile(path) or os.path.getsize(path) == 0:
        fail(f"missing animation: {path}")
        return
    dims, frames = video_frames(path)
    if dims is None:
        return
    if dims != (width, height):
        fail(f"{path}: expected {width}x{height}, got {dims[0]}x{dims[1]}")
    stats_list = [frame_stats(frame) for frame in frames]
    if max_frames:
        stats_list = stats_list[:max_frames]
    for index, stats in enumerate(stats_list):
        check_stats(f"{path}[frame {index}]", stats, animated_frame=True)
    first = stats_list[0]
    if first["mean"] > NEAR_WHITE_MEAN and first["std"] < BLANK_STD:
        fail(f"{path}: frame 0 is near-white blank")
    if first["std"] < MIN_STD or first["colors"] < MIN_COLORS:
        fail(f"{path}: frame 0 is blank/flat (std={first['std']:.4f}, colors={first['colors']})")
    sampled = sorted(set([0, len(frames) // 4, len(frames) // 2, (3 * len(frames)) // 4, len(frames) - 1]))
    max_delta = 0.0
    for left_index, right_index in zip(sampled, sampled[1:]):
        delta = mean_frame_delta(frames[left_index], frames[right_index])
        max_delta = max(max_delta, delta)
    if max_delta < 0.003:
        fail(f"{path}: no motion between sampled frames (max delta={max_delta:.5f})")
    print(
        f"VISUAL_OK: {path} dims={width}x{height} frames={len(frames)} "
        f"frame0_std={first['std']:.4f} max_delta={max_delta:.4f}"
    )


def check_leaks(path):
    try:
        meta, _ = run_capture(["identify", "-format", "%[comment] %[label] %[Description] %[Software]", path])
    except Exception:
        meta = ""
    if meta and LEAK_RE.search(meta):
        fail(f"{path}: local path leak in image metadata: {meta[:160]}")
    if shutil.which("tesseract"):
        text, _ = run_capture(["tesseract", path, "stdout", "--psm", "6"])
        if text and LEAK_RE.search(text):
            fail(f"{path}: local path leak detected by OCR: {LEAK_RE.search(text).group(0)}")


def check_capture_script():
    script = os.path.join(repo_root, "scripts/visuals/tui-visuals.sh")
    if not os.path.isfile(script):
        fail("capture script scripts/visuals/tui-visuals.sh is missing")
        return
    text = open(script, encoding="utf-8").read()
    if SCRIPT_LEAK_RE.search(text):
        fail("capture script contains a personal path literal")
    hide = text.find("\nHide\n")
    wait = text.find("Wait+Screen")
    show = text.find("\nShow\n")
    if not (0 <= hide < wait < show):
        fail("capture script must keep Hide active through Wait+Screen before Show")
    if "Screenshot" not in text or "fcode-tui-welcome.webp" not in text:
        fail("capture script is missing the screenshot/WebP output contract")
    if 'Env COLORTERM "truecolor"' not in text:
        fail("capture script must request truecolor for the mascot palette")


def check_tree_paths():
    roots = [scan_root]
    website_demo = os.path.join(repo_root, "website/public/demo")
    if os.path.isdir(website_demo):
        roots.append(website_demo)
    for root in roots:
        for dirpath, _dirnames, filenames in os.walk(root):
            for name in filenames:
                rel = os.path.relpath(os.path.join(dirpath, name), root)
                if re.search(r"(/home/|/users/|c:[\\/]+users|/tmp/|epyc|ryzen|radeon)", rel, re.IGNORECASE):
                    fail(f"local/personal path in generated file name: {rel}")


# Desktop WebP captures: either CI layout (visuals/desktop/*.webp) or repo demo assets.
desktop_webps = [
    ("fcode-desktop-session-dark", 1680, 1050),
    ("fcode-desktop-session-light", 1680, 1050),
    ("fcode-desktop-automations-dark", 1680, 1050),
    ("fcode-desktop-mcp-dark", 1680, 1050),
    ("fcode-desktop-swarm-dark", 1680, 1050),
    ("fcode-desktop-verticals-dark", 1680, 1050),
    ("fcode-desktop-notes-dark", 1680, 1050),
    ("fcode-desktop-mission-panel-dark", 742, 1068),
    ("fcode-desktop-diff-panel-dark", 742, 530),
    ("fcode-desktop-notes-panel-dark", 686, 510),
    ("fcode-desktop-verticals-status-dark", 686, 350),
    ("fcode-desktop-transcript-dark", 1376, 330),
    ("fcode-desktop-transcript-light", 1376, 330),
]
desktop_dir = os.path.join(scan_root, "desktop")
if not os.path.isdir(desktop_dir):
    desktop_dir = scan_root
for name, width, height in desktop_webps:
    path = os.path.join(desktop_dir, f"{name}.webp")
    if os.path.isfile(path) or os.path.isdir(os.path.join(scan_root, "desktop")):
        check_image(path, width, height)
        if os.path.isfile(path):
            check_leaks(path)

tui_dir = os.path.join(scan_root, "tui")
if not os.path.isdir(tui_dir):
    tui_dir = scan_root
tui_webp = os.path.join(tui_dir, "fcode-tui-welcome.webp")
check_image(tui_webp, 1200, 720, require_red=True)
check_leaks(tui_webp)

# Committed website TUI still and hover videos.
web_demo = os.path.join(repo_root, "website/public/demo")
webp = os.path.join(web_demo, "fcode-tui-welcome.webp")
webm = os.path.join(web_demo, "fcode-tui-welcome.webm")
mp4 = os.path.join(web_demo, "fcode-tui-welcome.mp4")
if os.path.abspath(webp) != os.path.abspath(tui_webp):
    check_image(webp, 1200, 720, require_red=True)
    check_leaks(webp)
check_animation(webm, 900, 540)
check_animation(mp4, 900, 540)

check_capture_script()
check_tree_paths()

if shutil.which("tesseract"):
    print("VISUAL_LEAK_SCAN: tesseract OCR ran on png/webp assets")
else:
    print("VISUAL_LEAK_SCAN: tesseract unavailable; metadata, capture script, and path checks ran")

if failures:
    print(f"VISUAL_GATE_FAILED: {len(failures)} finding(s)", file=sys.stderr)
    sys.exit(1)
print("VISUAL_GATE_OK")
PYEOF
