#!/usr/bin/env bash
# Generates synthetic, freely redistributable test media with the ffmpeg CLI
# (lavfi test sources only — no third-party content). Output goes to
# tests/fixtures/generated/ (git-ignored). Encoders that the local ffmpeg lacks
# are skipped with a message, so the script works on minimal builds too.
set -uo pipefail

OUT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/tests/fixtures/generated}"
mkdir -p "$OUT"
cd "$OUT"
FF=(ffmpeg -hide_banner -loglevel error -y)
V="testsrc2=size=640x360:rate=30"
A="sine=frequency=440:sample_rate=48000"

make() { # name, args...
  local name="$1"; shift
  [ -s "$name" ] && return 0
  if "${FF[@]}" "$@" "$name"; then echo "  ok   $name"; else echo "  skip $name (encoder unavailable)"; rm -f "$name"; fi
}

echo "Generating fixtures in $OUT"
cat > _chapters.txt <<'META'
;FFMETADATA1
title=Chapter Test
[CHAPTER]
TIMEBASE=1/1000
START=0
END=3000
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=3000
END=6000
title=Middle
[CHAPTER]
TIMEBASE=1/1000
START=6000
END=9000
title=Credits
META

make h264_aac.mp4      -f lavfi -i "$V:duration=10" -f lavfi -i "$A:duration=10" -ac 2 -c:v libx264 -preset veryfast -pix_fmt yuv420p -g 30 -c:a aac -b:a 128k -shortest
make hevc_opus.mkv     -f lavfi -i "$V:duration=6" -f lavfi -i "$A:duration=6" -c:v libx265 -preset ultrafast -x265-params log-level=error -c:a libopus -shortest
make vp9_opus.webm     -f lavfi -i "testsrc2=size=320x240:rate=25:duration=4" -f lavfi -i "$A:duration=4" -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -b:v 300k -c:a libopus -shortest
make av1.mkv           -f lavfi -i "testsrc2=size=320x240:rate=24:duration=2" -c:v libsvtav1 -preset 12
make mpeg2.ts          -f lavfi -i "$V:duration=4" -f lavfi -i "$A:duration=4" -c:v mpeg2video -q:v 4 -c:a mp2 -shortest
make mpeg4.avi         -f lavfi -i "$V:duration=3" -f lavfi -i "$A:duration=3" -c:v mpeg4 -q:v 5 -c:a libmp3lame -shortest
make theora.ogv        -f lavfi -i "testsrc2=size=320x240:rate=25:duration=3" -c:v libtheora -q:v 6
make h264_10bit.mkv    -f lavfi -i "$V:duration=3" -c:v libx264 -preset veryfast -pix_fmt yuv420p10le
make yuv422.mov        -f lavfi -i "$V:duration=2" -c:v prores_ks -profile:v 2
# FFV1 keeps odd 4:2:0 dimensions (libx264 would round them to even; testsrc2 too)
make odd_size.mkv      -f lavfi -i "testsrc=size=333x201:rate=30:duration=2" -c:v ffv1 -pix_fmt yuv420p
# display rotation must be set on a stream copy: on an encode the CLI would
# rotate the pixels itself (autorotate) and write no display matrix
make _unrotated.mp4    -f lavfi -i "testsrc2=size=320x180:rate=30:duration=2" -c:v libx264 -preset veryfast
make rotated.mp4       -display_rotation:v:0 90 -i _unrotated.mp4 -c copy
# Four solid stripes (red, green, blue, white) for renderer colour tests;
# FFV1 is lossless so the YUV values are exactly FFmpeg's BT.601 conversion.
STRIPES="-f lavfi -i color=c=red:s=32x64:d=0.2 -f lavfi -i color=c=lime:s=32x64:d=0.2 -f lavfi -i color=c=blue:s=32x64:d=0.2 -f lavfi -i color=c=white:s=32x64:d=0.2 -filter_complex hstack=inputs=4"
# shellcheck disable=SC2086
make colors_420p.mkv  $STRIPES -c:v ffv1 -pix_fmt yuv420p
# shellcheck disable=SC2086
make colors_420p10.mkv $STRIPES -c:v ffv1 -pix_fmt yuv420p10le
make interlaced.ts     -f lavfi -i "testsrc2=size=720x576:rate=25:duration=2" -vf "tinterlace=mode=interleave_top,setfield=tff" -flags +ildct+ilme -c:v mpeg2video -q:v 4
make chapters.mkv      -f lavfi -i "$V:duration=9" -f lavfi -i "$A:duration=9" -i _chapters.txt -map 0 -map 1 -map_metadata 2 -map_chapters 2 -c:v libx264 -preset veryfast -c:a aac -shortest
make multi_audio.mkv   -f lavfi -i "$V:duration=5" -f lavfi -i "sine=frequency=440:duration=5" -f lavfi -i "sine=frequency=880:duration=5" -map 0 -map 1 -map 2 -c:v libx264 -preset veryfast -c:a aac -metadata:s:a:0 language=eng -metadata:s:a:1 language=fre -metadata:s:a:1 title=Commentary -shortest
# audio-only
make tone.mp3     -f lavfi -i "$A:duration=5" -c:a libmp3lame -b:a 128k
make tone.flac    -f lavfi -i "$A:duration=5" -c:a flac
make tone.wav     -f lavfi -i "$A:duration=5" -c:a pcm_s16le
make tone.ogg     -f lavfi -i "$A:duration=5" -c:a libvorbis
make tone.opus    -f lavfi -i "$A:duration=5" -c:a libopus
make tone.m4a     -f lavfi -i "$A:duration=5" -c:a aac
make tone_51.flac -f lavfi -i "$A:duration=3" -filter_complex "[0]asplit=6[a][b][c][d][e][f];[a][b][c][d][e][f]join=inputs=6:channel_layout=5.1" -c:a flac

# subtitles (written by hand, then muxed)
cat > subs.srt <<'SRT'
1
00:00:00,500 --> 00:00:02,500
Hello from <i>Aether</i> subtitles

2
00:00:03,000 --> 00:00:05,000
Second line
with two rows

3
00:00:06,000 --> 00:00:08,000
Ünïcödé ✓ 字幕
SRT
cat > subs.ass <<'ASS'
[Script Info]
ScriptType: v4.00+
PlayResX: 640
PlayResY: 360

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,sans-serif,28,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1
Style: Top,sans-serif,24,&H0000FFFF,&H000000FF,&H00000000,&H64000000,1,0,0,0,100,100,0,0,1,2,1,8,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.50,0:00:04.00,Default,,0,0,0,,Styled {\b1}ASS{\b0} subtitle
Dialogue: 0,0:00:01.00,0:00:05.00,Top,,0,0,0,,{\c&H00FF00&}Top aligned
ASS
make with_subs.mkv -f lavfi -i "$V:duration=9" -f lavfi -i "$A:duration=9" -i subs.srt -i subs.ass -map 0 -map 1 -map 2 -map 3 -c:v libx264 -preset veryfast -c:a aac -c:s:0 srt -c:s:1 ass -metadata:s:s:0 language=eng -metadata:s:s:1 language=jpn
[ -s h264_aac.srt ] || cp subs.srt h264_aac.srt

# damaged media: truncated and byte-corrupted copies
if [ -s h264_aac.mp4 ] && [ ! -s truncated.mp4 ]; then head -c 300000 h264_aac.mp4 > truncated.mp4; fi
if [ -s hevc_opus.mkv ] && [ ! -s corrupted.mkv ]; then
  cp hevc_opus.mkv corrupted.mkv
  size=$(stat -c %s corrupted.mkv 2>/dev/null || stat -f %z corrupted.mkv)
  for off in $((size/5)) $((size/3)) $((size/2)) $((size*2/3)); do
    printf '\xde\xad\xbe\xef\x00\xff\x13\x37' | dd of=corrupted.mkv bs=1 seek="$off" conv=notrunc status=none
  done
fi
printf 'not a media file at all' > garbage.mp4
cat > playlist.m3u8 <<'M3U'
#EXTM3U
#EXTINF:10,Test pattern (H.264)
h264_aac.mp4
#EXTINF:5,Tone (FLAC)
tone.flac
M3U
echo "Done."
