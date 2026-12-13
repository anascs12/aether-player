#!/usr/bin/env bash
# Silent CPU/memory measurements of aether (and mpv for comparison).
#
#   benchmarks/run.sh [--xvfb] [CASE...]
#   cases: idle h264-hw h264-sw hevc10-hw hevc10-sw mpv-h264-hw mpv-h264-sw
#          mpv-hevc10-hw mpv-hevc10-sw          (default: all)
#
# Prints one line per case: average CPU (% of one core) over a 15 s window
# after a 6 s warm-up, resident memory, peak resident memory, thread count.
#
# Guarantees, because this runs on people's desktops:
#   * SILENT: the clips have no audio stream, aether runs with a config
#     dir that has [audio] muted = true and volume = 0.0, and mpv runs with
#     --no-audio --ao=null.
#   * Only processes this script started are measured or stopped; another
#     aether or mpv the user is running is never touched.
#   * Nothing outside target/bench is written.
#
# With --xvfb everything runs on a virtual X server. Xvfb has no GPU, so
# Mesa renders on the CPU (llvmpipe) and CPU figures include that work.
# Without --xvfb windows open on the current display.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/target/bench"
BIN="${AETHER_BIN:-$ROOT/target/release/aether}"
WARM=6 WIN=15
mkdir -p "$OUT"

XV=()
if [ "${1:-}" = "--xvfb" ]; then
  XV=(env -u WAYLAND_DISPLAY xvfb-run -a -s "-screen 0 1920x1080x24")
  shift
fi

# --- inputs ---------------------------------------------------------------
[ -x "$BIN" ] || { echo "build first: cargo build --release -p aether-app" >&2; exit 1; }
# Clips are synthetic (lavfi testsrc2), video only, and made on first use.
# Encoding the 4K HEVC clip takes minutes of full CPU. Output goes to a
# temporary name first, so an interrupted encode is never reused.
FF=(nice -n 19 ffmpeg -hide_banner -loglevel error -y)
H264="$OUT/h264_1080p30.mp4" HEVC="$OUT/hevc10_2160p30.mp4"
clip() { # path ffmpeg-args...
  local path=$1; shift
  [ -s "$path" ] && return 0
  echo "# encoding $(basename "$path") (one time)" >&2
  "${FF[@]}" -f lavfi "$@" -an -f mp4 "$path.part" && mv "$path.part" "$path"
}
h264() { clip "$H264" -i "testsrc2=size=1920x1080:rate=30" -t 40 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p -b:v 8M; }
hevc() { clip "$HEVC" -i "testsrc2=size=3840x2160:rate=30" -t 30 \
  -c:v libx265 -pix_fmt yuv420p10le -b:v 20M -x265-params log-level=error; }

config() { # dir hwdec
  mkdir -p "$1"
  cat > "$1/settings.toml" <<EOF
[general]
resume_playback = false
remember_recent = false
system_media_controls = false
inhibit_screensaver = false
remember_window_size = false

[video]
hardware_decoding = "$2"

[audio]
volume = 0.0
muted = true
EOF
}
config "$OUT/cfg-hw" auto
config "$OUT/cfg-sw" off

# --- measurement ----------------------------------------------------------
is_ours() { # pid launcher -> true if pid descends from launcher
  local a=$1
  while [ "$a" -gt 1 ]; do
    [ "$a" = "$2" ] && return 0
    a=$(awk '{print $4}' "/proc/$a/stat" 2>/dev/null || echo 1)
  done
  return 1
}

measure() { # name process-name command...
  local name=$1 pat=$2; shift 2
  "$@" >/dev/null 2>&1 &
  local launcher=$! pid="" c
  for _ in $(seq 1 100); do
    for c in $(pgrep -x "$pat" || true); do
      if is_ours "$c" "$launcher"; then pid=$c; break; fi
    done
    [ -n "$pid" ] && break
    sleep 0.1
  done
  if [ -z "$pid" ]; then
    echo "$name: did not start"
    kill "$launcher" 2>/dev/null || true
    return
  fi
  sleep "$WARM"
  local tck u1 s1 u2 s2 t1 t2
  tck=$(getconf CLK_TCK)
  read -r u1 s1 < <(awk '{print $14, $15}' "/proc/$pid/stat")
  t1=$(date +%s.%N)
  sleep "$WIN"
  read -r u2 s2 < <(awk '{print $14, $15}' "/proc/$pid/stat")
  t2=$(date +%s.%N)
  local rss hwm thr
  rss=$(awk '/VmRSS/{print $2}' "/proc/$pid/status")
  hwm=$(awk '/VmHWM/{print $2}' "/proc/$pid/status")
  thr=$(awk '/Threads/{print $2}' "/proc/$pid/status")
  printf '%-30s cpu=%6.1f%%  rss=%6.1f MiB  peak=%6.1f MiB  threads=%s\n' "$name" \
    "$(echo "($u2+$s2-$u1-$s1)/$tck/($t2-$t1)*100" | bc -l)" \
    "$(echo "$rss/1024" | bc -l)" "$(echo "$hwm/1024" | bc -l)" "$thr"
  kill "$pid" 2>/dev/null || true
  wait "$launcher" 2>/dev/null || true
  sleep 2
}

app() { measure "$1" aether "${XV[@]}" "$BIN" --config-dir "$OUT/$2" ${3:+"$3"}; }
mpvr() { measure "$1" mpv "${XV[@]}" mpv --no-config --really-quiet --no-audio --ao=null \
  --loop-file=inf --hwdec="$2" "$3"; }

cases=("$@")
[ ${#cases[@]} -gt 0 ] || cases=(idle h264-hw h264-sw hevc10-hw hevc10-sw
  mpv-h264-hw mpv-h264-sw mpv-hevc10-hw mpv-hevc10-sw)
echo "# $(date -Iseconds) ${XV:+(Xvfb) }$(uname -m)"
for c in "${cases[@]}"; do
  case $c in
    idle)          app "aether idle" cfg-hw ;;
    h264-hw)       h264 && app "aether 1080p H.264 hw" cfg-hw "$H264" ;;
    h264-sw)       h264 && app "aether 1080p H.264 sw" cfg-sw "$H264" ;;
    hevc10-hw)     hevc && app "aether 2160p HEVC10 hw" cfg-hw "$HEVC" ;;
    hevc10-sw)     hevc && app "aether 2160p HEVC10 sw" cfg-sw "$HEVC" ;;
    mpv-h264-hw)   h264 && mpvr "mpv 1080p H.264 hw" vaapi "$H264" ;;
    mpv-h264-sw)   h264 && mpvr "mpv 1080p H.264 sw" no "$H264" ;;
    mpv-hevc10-hw) hevc && mpvr "mpv 2160p HEVC10 hw" vaapi "$HEVC" ;;
    mpv-hevc10-sw) hevc && mpvr "mpv 2160p HEVC10 sw" no "$HEVC" ;;
    *) echo "unknown case $c" >&2; exit 1 ;;
  esac
done
