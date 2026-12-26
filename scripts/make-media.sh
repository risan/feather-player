#!/bin/bash
# Makes every test file in media/. Run it in WSL or on Linux with ffmpeg and python3.
# A file that exists is kept.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p media
cd media

FFMPEG=(ffmpeg -hide_banner -loglevel error -nostdin -threads 4)
STEREO=(-f lavfi -i "sine=frequency=440:beep_factor=4:sample_rate=48000" -ac 2)

make() {
    local out=$1
    shift

    if [[ ! -s $out ]]; then
        echo "making $out"
        "${FFMPEG[@]}" "$@" "part-$out"
        mv "part-$out" "$out"
    fi
}

picture() {
    echo "testsrc2=size=$1:rate=$2"
}

# One file of each kind that the graphics card decodes.
make h264_1080p.mkv -f lavfi -i "$(picture 1920x1080 60)" -t 20 -c:v libx264 -preset veryfast -pix_fmt yuv420p
make hevc_4k10.mkv -f lavfi -i "$(picture 3840x2160 60)" -t 10 -c:v libx265 -preset ultrafast -pix_fmt yuv420p10le \
    -x265-params log-level=error:pools=4
make av1_1080p.mkv -f lavfi -i "$(picture 1920x1080 30)" -t 10 -c:v libsvtav1 -preset 10 -pix_fmt yuv420p
make vp9_1080p.webm -f lavfi -i "$(picture 1920x1080 30)" "${STEREO[@]}" -t 10 -c:v libvpx-vp9 -deadline realtime \
    -cpu-used 8 -row-mt 1 -b:v 4M -pix_fmt yuv420p -c:a libopus

# Formats that only the processor decodes.
make mpeg4.avi -f lavfi -i "$(picture 720x576 25)" "${STEREO[@]}" -t 20 -c:v mpeg4 -q:v 5 -c:a libmp3lame
make h264_10bit.mkv -f lavfi -i "$(picture 1280x720 30)" "${STEREO[@]}" -t 20 -c:v libx264 -preset veryfast \
    -pix_fmt yuv420p10le -c:a aac

# Pixels that are not square: 720x480 shown as 16:9.
make anamorphic.mkv -f lavfi -i "$(picture 720x480 30)" -t 10 -vf setsar=32/27 -c:v libx264 -preset veryfast \
    -pix_fmt yuv420p

# Long files with sound, for the sync test. Sound starts to beep at each second.
make sync_1080p.mkv -f lavfi -i "$(picture 1920x1080 30)" "${STEREO[@]}" -t 90 -c:v libx264 -preset veryfast \
    -pix_fmt yuv420p -c:a aac
make sync_4k10.mkv -f lavfi -i "$(picture 3840x2160 24)" "${STEREO[@]}" -t 90 -c:v libx265 -preset ultrafast \
    -pix_fmt yuv420p10le -x265-params log-level=error:pools=4 -c:a aac

# Music, one with cover art, which is a picture stream that must not count as video.
make cover.png -f lavfi -i "color=c=teal:size=1000x1000" -frames:v 1
make music.mp3 "${STEREO[@]}" -i cover.png -map 0:a -map 1:v -t 90 -c:a libmp3lame -c:v copy -id3v2_version 3 \
    -disposition:v attached_pic
make music.flac "${STEREO[@]}" -t 90 -c:a flac

# Silence, then a tone from exactly 5 s. It checks that sound keeps its place in time.
make onset.mkv -f lavfi -i "aevalsrc='if(gte(t,5),sin(2*PI*440*t),0)':sample_rate=48000" -t 10 -ac 2 -c:a flac

# Damaged files.
python3 -I - <<'PY'
import os
import random

def write(name, data):
    if not os.path.exists(name):
        print("making", name)
        with open(name, "wb") as out:
            out.write(data)

def read(name):
    with open(name, "rb") as source:
        return source.read()

noise = random.Random(1)
video = read("sync_1080p.mkv")
music = read("music.flac")

write("broken_empty.mkv", b"")
write("broken_text.mp4", b"This is not a video.\n" * 200)
write("broken_noise.mkv", noise.randbytes(1 << 20))
write("broken_header.mkv", video[:2000])
write("broken_cut.mkv", video[: len(video) * 2 // 5])
write("broken_cut.flac", music[: len(music) // 2])

holes = bytearray(video[: len(video) // 4])

for _ in range(400):
    at = noise.randrange(100_000, len(holes) - 4096)
    holes[at : at + 512] = noise.randbytes(512)

write("broken_holes.mkv", bytes(holes))
PY

# An MP4 keeps its index at the end unless told otherwise, so cutting it leaves nothing to read.
make whole.mp4 -i sync_1080p.mkv -t 30 -c copy
make whole_faststart.mp4 -i sync_1080p.mkv -t 30 -c copy -movflags +faststart
[[ -s broken_cut.mp4 ]] || head -c $(($(stat -c %s whole.mp4) / 2)) whole.mp4 > broken_cut.mp4
[[ -s broken_cut_faststart.mp4 ]] ||
    head -c $(($(stat -c %s whole_faststart.mp4) / 2)) whole_faststart.mp4 > broken_cut_faststart.mp4
