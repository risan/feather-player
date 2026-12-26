#!/bin/bash
# Makes every test file in media/. Run it in WSL or on Linux with ffmpeg and python3.
# A file that exists is kept. A file gets its name only when it is complete, so an interrupted run
# can be started again.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p media
cd media

# -y overwrites what an interrupted run left of a `part-` file.
FFMPEG=(ffmpeg -hide_banner -loglevel error -nostdin -y -threads 4)
STEREO=(-f lavfi -i "sine=frequency=440:beep_factor=4:sample_rate=48000" -ac 2)

make() {
    local out=$1
    local part
    part="$(dirname "$out")/part-$(basename "$out")"
    shift

    if [[ ! -s $out ]]; then
        echo "making $out"
        "${FFMPEG[@]}" "$@" "$part"
        mv "$part" "$out"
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
        with open("part-" + name, "wb") as out:
            out.write(data)
        os.replace("part-" + name, name)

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
# cut <name> <source>: the first half of a file.
cut() {
    local part
    part="$(dirname "$1")/part-$(basename "$1")"

    if [[ ! -s $1 ]]; then
        head -c $(($(stat -c %s "$2") / 2)) "$2" > "$part"
        mv "$part" "$1"
    fi
}

cut broken_cut.mp4 whole.mp4
cut broken_cut_faststart.mp4 whole_faststart.mp4

# Playlists that name another file, which must never be opened.
SMALL=(-f lavfi -i "$(picture 320x180 25)")
TONE=(-f lavfi -i "sine=frequency=440:sample_rate=48000")
make second.ts "${SMALL[@]}" "${TONE[@]}" -t 2 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac
make second.mp4 "${SMALL[@]}" -t 2 -c:v libx264 -preset veryfast -pix_fmt yuv420p \
    -movflags frag_keyframe+empty_moov+default_base_moof

text() {
    [[ -s $1 ]] || printf '%s\n' "${@:2}" > "$1"
}

text names_hls.m3u8 '#EXTM3U' '#EXT-X-TARGETDURATION:2' '#EXTINF:2.0,' second.ts '#EXT-X-ENDLIST'
text names_dash.mpd '<?xml version="1.0"?>' \
    '<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S"' \
    '  profiles="urn:mpeg:dash:profile:isoff-on-demand:2011">' \
    '<Period><AdaptationSet mimeType="video/mp4">' \
    '<Representation id="v" bandwidth="100000" width="320" height="180" codecs="avc1.64000d">' \
    '<BaseURL>second.mp4</BaseURL></Representation></AdaptationSet></Period></MPD>'
# A concat script that calls itself a video.
text names_concat.mkv 'ffconcat version 1.0' 'file second.ts'

# The picture changes from 8 to 10 bits half way, which the graphics card cannot follow.
MID=(-f lavfi -i "$(picture 640x360 30)" -t 3 -c:v libx264 -preset veryfast)
make format_8.ts "${MID[@]}" -pix_fmt yuv420p
make format_10.ts "${MID[@]}" -pix_fmt yuv420p10le -output_ts_offset 3
[[ -s format_change.ts ]] || { cat format_8.ts format_10.ts > part-format_change.ts && mv part-format_change.ts format_change.ts; }

# The same for sound: 48 kHz, then 44.1 kHz.
make rate_48.ac3 "${TONE[@]}" -t 2 -ac 2 -ar 48000 -c:a ac3
make rate_44.ac3 "${TONE[@]}" -t 2 -ac 2 -ar 44100 -c:a ac3
[[ -s rate_change.ac3 ]] || { cat rate_48.ac3 rate_44.ac3 > part-rate_change.ac3 && mv part-rate_change.ac3 rate_change.ac3; }

# Sound that is nothing but noise after 1 s, far more of it than the player queues.
NOISE="aevalsrc=random(0)|random(1)|random(2)|random(3)|random(4)|random(5)|random(6)|random(7):sample_rate=192000"
make sound_dies.mkv "${SMALL[@]}" -f lavfi -i "$NOISE" -t 8 -c:v libx264 -preset veryfast -pix_fmt yuv420p \
    -c:a flac -sample_fmt s16 -frame_size 256 -bsf:a "noise=amount='gt(pts*tb,1)'"
# A broken first picture, and a picture stream with nothing but noise.
# The packets are damaged in a second pass: in the first one, they are dropped instead.
make whole_small.mkv "${SMALL[@]}" "${TONE[@]}" -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -g 25 -c:a aac
make broken_first.mkv -i whole_small.mkv -c copy -bsf:v "noise=amount='eq(n,0)'"
make broken_picture.mkv -i whole_small.mkv -c copy -bsf:v "noise=amount=1"

# Many tiny packets of sound: 14000 of them in little more than 1 MB.
make many_packets.mkv -f lavfi -i "$(picture 160x90 1)" "${TONE[@]}" -t 300 -c:v libx264 -preset veryfast \
    -pix_fmt yuv420p -c:a aac -b:a 32k

# A cover of many megabytes, which the player must scale down and free.
make cover_big.jpg -f lavfi -i "nullsrc=size=3500x3500,geq=r='random(1)*255':g='random(2)*255':b='random(3)*255'" \
    -frames:v 1 -q:v 2
make music_big_cover.mp3 "${STEREO[@]}" -i cover_big.jpg -map 0:a -map 1:v -t 90 -c:a libmp3lame -c:v copy \
    -id3v2_version 3 -disposition:v attached_pic

# Covers that are not square, and whose middle square starts at an odd column or row. The sides are
# red and blue, and only the middle is green.
# cover <name> <size> <box of one side> <box of the other> <pixel format> <cover file>
cover() {
    make "$6" -f lavfi -i "color=c=0x00ff00:size=$2,format=rgb24,drawbox=$3:color=red:t=fill,drawbox=$4:color=blue:t=fill" \
        -frames:v 1 -pix_fmt "$5"
    make "$1" "${STEREO[@]}" -i "$6" -map 0:a -map 1:v -t 1 -c:a libmp3lame -c:v copy -id3v2_version 3 \
        -disposition:v attached_pic
}
cover cover_wide.mp3 903x600 x=0:y=0:w=150:h=600 x=753:y=0:w=150:h=600 rgb24 cover_wide.png
cover cover_wide_jpeg.mp3 903x600 x=0:y=0:w=150:h=600 x=753:y=0:w=150:h=600 yuvj420p cover_wide.jpg
cover cover_tall.mp3 600x903 x=0:y=0:w=600:h=150 x=0:y=753:w=600:h=150 pal8 cover_tall.png

# A cover of a few bytes that takes 147 MB to decode, more than the player accepts.
make cover_huge.png -f lavfi -i "color=c=red:size=7000x7000" -frames:v 1 -pix_fmt rgb24
make music_huge_cover.mp3 "${STEREO[@]}" -i cover_huge.png -map 0:a -map 1:v -t 3 -c:a libmp3lame -c:v copy \
    -id3v2_version 3 -disposition:v attached_pic

# A tone whose times jump 1 s ahead half way.
make sound_gap.mkv -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=4" -af "asetpts='if(gte(T,2),PTS+1/TB,PTS)'" \
    -ac 2 -c:a flac

# Two folders with made-up names for scripts/drive.ps1. Their sound is silent.
SILENCE=(-f lavfi -i "anullsrc=sample_rate=48000:channel_layout=stereo")
mkdir -p drive/Trips drive/Songs
make drive/cover.png -f lavfi -i "gradients=size=900x900:c0=0x8fb6d9:c1=0x1f3d2b:x0=0:y0=0:x1=900:y1=900:speed=0.00001" \
    -frames:v 1
# video <name> <seconds> <size> <codec arguments>
video() {
    make "drive/Trips/$1" -f lavfi -i "$(picture "$3" 30)" "${SILENCE[@]}" -t "$2" -pix_fmt yuv420p "${@:4}"
}
video "Hill walk 1.mkv" 120 1280x720 -c:v libx264 -preset veryfast -c:a aac
video "Hill walk 2.mp4" 20 640x360 -c:v libx264 -preset veryfast -c:a aac
video "Hill walk 10.mkv" 20 1280x720 -c:v libx264 -preset veryfast -c:a aac
video "Market day by the old harbour, a long walk in the rain.webm" 10 640x360 -c:v libvpx-vp9 -deadline realtime \
    -cpu-used 8 -c:a libopus
text drive/Trips/notes.txt "Not a file that plays."

# song <name> <seconds> <title> <artist> <album>
song() {
    make "drive/Songs/$1" "${SILENCE[@]}" -i drive/cover.png -map 0:a -map 1:v -t "$2" -c:v copy \
        -disposition:v attached_pic -metadata title="$3" -metadata artist="$4" -metadata album="$5"
}
song "01 Rainy Terrace.flac" 4 "Rainy Terrace" "The Paper Lanterns" "Small Hours"
song "02 Quiet Harbour.flac" 247 "Quiet Harbour" "The Paper Lanterns" "Small Hours"
make "drive/Songs/03 untitled recording.flac" "${SILENCE[@]}" -t 60 -c:a flac
text "drive/Songs/04 broken take.mp3" "This is not music."

# A track that is cut off half way, and one that follows it.
mkdir -p drive/Cut drive/Odd
make whole_silent.mka "${SILENCE[@]}" -t 6 -c:a pcm_s16le
cut "drive/Cut/01 cut short.mka" whole_silent.mka
make "drive/Cut/02 next.flac" "${SILENCE[@]}" -t 30 -c:a flac
# A video that does not say how long it is: its Duration element is blanked into a Void one.
if [[ ! -s "drive/Odd/no length.mkv" ]]; then
    "${FFMPEG[@]}" -f lavfi -i "$(picture 640x360 30)" "${SILENCE[@]}" -t 60 -c:v libx264 -preset veryfast \
        -pix_fmt yuv420p -c:a aac -f matroska pipe:1 |
        perl -0777 -pe 's/\x44\x89\x88.{8}/\xec\x89\0\0\0\0\0\0\0\0\0/s' > "drive/Odd/part.mkv"
    mv "drive/Odd/part.mkv" "drive/Odd/no length.mkv"
fi
