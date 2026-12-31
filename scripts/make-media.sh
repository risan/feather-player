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

# join <name> <part> <part>...
join() {
    [[ -s $1 ]] || { cat "${@:2}" > "part-$1" && mv "part-$1" "$1"; }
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
join format_change.ts format_8.ts format_10.ts

# The same for sound: 48 kHz, then 44.1 kHz.
make rate_48.ac3 "${TONE[@]}" -t 2 -ac 2 -ar 48000 -c:a ac3
make rate_44.ac3 "${TONE[@]}" -t 2 -ac 2 -ar 44100 -c:a ac3
join rate_change.ac3 rate_48.ac3 rate_44.ac3

# Sound that is nothing but noise after 1 s, far more of it than the player queues.
NOISE="aevalsrc=random(0)|random(1)|random(2)|random(3)|random(4)|random(5)|random(6)|random(7):sample_rate=192000"
make gap.mkv "${SMALL[@]}" -t 12 -vf "select='lt(t,3)+gte(t,9)'" -fps_mode vfr -c:v libx264 -preset veryfast -bf 3 \
    -pix_fmt yuv420p -g 1000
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

# A picture that the file marks as turned, as phones do. A red band marks the side that is up when it
# is turned right.
# band <name> <box>
band() {
    make "$1" -f lavfi -i "color=c=0x2040a0:size=640x360:rate=30,drawbox=$2:color=red:t=fill" -t 4 -c:v libx264 \
        -preset veryfast -pix_fmt yuv420p
}
band band_left.mp4 x=0:y=0:w=80:h=360
band band_bottom.mp4 x=0:y=280:w=640:h=80
band band_right.mp4 x=560:y=0:w=80:h=360
# ffmpeg counts the turn against the clock.
make turn_90.mp4 -display_rotation -90 -i band_left.mp4 -c copy
make turn_180.mp4 -display_rotation 180 -i band_bottom.mp4 -c copy
make turn_270.mp4 -display_rotation 90 -i band_right.mp4 -c copy

# Interlaced: each field has its own brightness, so lines that are woven together make stripes.
make interlaced.mkv -f lavfi -i "color=c=black:size=720x576:rate=50,format=gray,geq=lum='mod(N\,4)*60+30'" -t 20 \
    -vf tinterlace=interleave_top -c:v libx264 -preset veryfast -pix_fmt yuv420p -flags +ildct+ilme \
    -x264-params tff=1

# Timestamps that jump 100 s forwards and back, as where a recording was joined.
JOINED=(-f lavfi -i "$(picture 320x180 30)" "${STEREO[@]}" -t 6 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac)
make jump_0.ts "${JOINED[@]}"
make jump_100.ts "${JOINED[@]}" -output_ts_offset 100
join jump_forward.ts jump_0.ts jump_100.ts
join jump_back.ts jump_100.ts jump_0.ts
# Three parts with a key picture each second, for seeks that pass two joins.
for offset in 0 100 200; do
    make "keys_$offset.ts" "${JOINED[@]}" -g 30 -output_ts_offset "$offset"
done
join jump_twice.ts keys_0.ts keys_100.ts keys_200.ts

# Subtitles with made-up words. A cue covers each 10 s, so a picture tells which one shows.
mkdir -p drive/Film drive/Other drive/Long
python3 -I - <<'PY'
import os
import struct


def write(name, data):
    if not os.path.exists(name):
        print("making", name)
        with open(name + ".part", "wb") as out:
            out.write(data)
        os.replace(name + ".part", name)


def time(seconds, mark):
    return f"{seconds // 3600:02}:{seconds // 60 % 60:02}:{seconds % 60:02}{mark}000"


def srt(language, more=""):
    cues = []

    for n in range(9):
        words = f"{language} {n + 1}" + (more if n == 0 else "")
        cues.append(f"{n + 1}\n{time(10 * n, ',')} --> {time(10 * n + 10, ',')}\n{words}\n")

    return "\n".join(cues).encode()


def vtt(language):
    cues = [f"{time(10 * n, '.')} --> {time(10 * n + 10, '.')}\n{language} {n + 1}\n" for n in range(9)]

    return ("WEBVTT\n\n" + "\n".join(cues)).encode()


def ass(language):
    head = (
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize\nStyle: Default,Arial,20\n\n[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    )
    lines = []

    for n in range(9):
        start, end = time(10 * n, "."), time(10 * n + 10, ".")
        words = "{\\pos(3,4)}" + f"{language} {n + 1}" + "{\\p1}m 0 0 l 9 9{\\p0}"
        lines.append(f"Dialogue: 0,{start[1:-1]},{end[1:-1]},Default,,0,0,0,,{words}\n")

    return (head + "".join(lines)).encode()


def segment(seconds, kind, content):
    return b"PG" + struct.pack(">IIBH", round(seconds * 90000), 0, kind, len(content)) + content


# A picture subtitle of a Blu-ray for each (start, end): a white box with a black edge on a screen of
# 1920 x 1080. Without an end it stays until the next one.
def boxes(times):
    left, top, width, height = 660, 960, 600, 80

    # A row is runs of one colour: here long ones of a length of 14 bits, and an end.
    def run(length, number):
        return struct.pack(">BHB", 0, 0xC000 | length, number)

    edge = run(width, 1) + b"\0\0"
    middle = run(10, 1) + run(width - 20, 2) + run(10, 1) + b"\0\0"
    rows = edge * 10 + middle * (height - 20) + edge * 10
    window = struct.pack(">BBHHHH", 1, 0, left, top, width, height)
    # Number, Y, Cr, Cb and alpha.
    colours = bytes([0, 0]) + bytes([1, 16, 128, 128, 255]) + bytes([2, 235, 128, 128, 255])
    picture = struct.pack(">HBB", 0, 0, 0xC0) + (len(rows) + 4).to_bytes(3, "big")
    picture += struct.pack(">HH", width, height) + rows
    # ffmpeg counts from the first one, so an empty one is at the start.
    out = segment(0, 0x16, struct.pack(">HHBHBBBB", 1920, 1080, 0x10, 99, 0x80, 0, 0, 0)) + segment(0, 0x80, b"")

    for number, (start, end) in enumerate(times):
        shown = struct.pack(">HHBHBBBB", 1920, 1080, 0x10, 2 * number, 0x80, 0, 0, 1)
        shown += struct.pack(">HBBHH", 0, 0, 0, left, top)
        out += segment(start, 0x16, shown) + segment(start, 0x17, window) + segment(start, 0x14, colours)
        out += segment(start, 0x15, picture) + segment(start, 0x80, b"")

        if end:
            nothing = struct.pack(">HHBHBBBB", 1920, 1080, 0x10, 2 * number + 1, 0, 0, 0, 0)
            out += segment(end, 0x16, nothing) + segment(end, 0x17, window) + segment(end, 0x80, b"")

    return out


# Picture subtitles with nothing in them.
def pgs():
    out = b""

    for seconds in (1, 5):
        composition = struct.pack(">HHBHBBBB", 1280, 720, 0x10, seconds, 0x80, 0, 0, 0)
        out += segment(seconds, 0x16, composition) + segment(seconds, 0x80, b"")

    return out


# Hostile: tags that close only at the end of a long line, and together more than may wait for the
# player. ffmpeg splits a line of 4096 or more.
hostile = "\n".join(["<" * 4000 + ">"] * 7)
write("hostile.srt", "\n".join(f"{n + 1}\n00:00:00,{n:03} --> 00:00:09,000\n{hostile}\n" for n in range(200)).encode())
write("english.srt", srt("English", "\n<i>over two lines</i>"))
write("signs.ass", ass("Signs"))
write("french.vtt", vtt("French"))
write("picture.sup", pgs())
write("boxes.sup", boxes([(2, 4), (6, None), (8, 9), (21, 25)]))
write(
    "chapters.txt",
    b";FFMETADATA1\n"
    b"[CHAPTER]\nTIMEBASE=1/1\nSTART=0\nEND=10\ntitle=Harbour\n"
    b"[CHAPTER]\nTIMEBASE=1/1\nSTART=10\nEND=20\n"
    b"[CHAPTER]\nTIMEBASE=1/1\nSTART=20\nEND=40\ntitle=Bridge \\& lake\n",
)
write("drive/Film/Evening ferry.de.srt", srt("Deutsch"))
write("drive/Other/extra words.srt", srt("Extra"))
PY

# Two sound tracks and four subtitle tracks, none of them flagged. The second sound track is a level
# that does not change, which tells it from the first and cannot be heard.
LEVEL=(-f lavfi -i "aevalsrc=exprs=0.001|0.001:sample_rate=48000:channel_layout=stereo")
make "drive/Film/Evening ferry.mkv" -f lavfi -i "gradients=size=1280x720:rate=30:c0=0x23507a:c1=0xd79a5b:speed=0.01" \
    "${SILENCE[@]}" "${LEVEL[@]}" -i english.srt -i signs.ass -i french.vtt -i picture.sup \
    -map 0 -map 1 -map 2 -map 3 -map 4 -map 5 -map 6 -t 90 -c:v libx264 -preset veryfast -pix_fmt yuv420p \
    -c:a flac -c:s:0 srt -c:s:1 ass -c:s:2 webvtt -c:s:3 copy -default_mode passthrough -disposition 0 \
    -metadata:s:a:0 language=eng -metadata:s:a:1 language=deu -metadata:s:a:1 title=Commentary \
    -metadata:s:s:0 language=eng -metadata:s:s:1 language=deu -metadata:s:s:1 title=Signs \
    -metadata:s:s:2 language=fra -metadata:s:s:3 language=jpn
# Picture subtitles of a Blu-ray, a DVD and television, on a film that is cut at the top and the bottom,
# with chapters. Its sound begins at 20 s, at once and as loud as it stays.
make pictures.mkv -f lavfi -i "gradients=size=1920x800:rate=24:c0=0x23507a:c1=0x5b2a3a:speed=0.01" \
    -f lavfi -i "aevalsrc=exprs=0.05*gte(t\,20)|0.05*gte(t\,20):sample_rate=48000" -i boxes.sup \
    -fix_sub_duration -i boxes.sup -i chapters.txt \
    -map 0 -map 1 -map 2 -map 3 -map 3 -map_chapters 4 -t 40 -c:v libx264 -preset veryfast \
    -pix_fmt yuv420p -g 48 -c:a flac -c:s:0 copy -c:s:1 dvdsub -c:s:2 dvbsub -default_mode passthrough -disposition 0 \
    -metadata:s:s:0 language=eng -metadata:s:s:1 language=eng -metadata:s:s:2 language=eng
# A DVD can have a film of half the size, and does not say which screen its subtitles are for.
for lines in 240 288; do
    make half_size_$lines.vob -f lavfi -i "$(picture 352x$lines 25)" "${SILENCE[@]}" -fix_sub_duration -i boxes.sup \
        -map 0 -map 1 -map 2 -t 10 -c:v mpeg2video -b:v 1M -c:a ac3 -c:s dvdsub
done
make hostile_cues.mkv -f lavfi -i "$(picture 320x180 10)" "${SILENCE[@]}" -i hostile.srt -t 20 \
    -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a flac -c:s copy
# The subtitles that MP4 has.
make mov_text.mp4 -i whole_small.mkv -i english.srt -map 0 -map 1 -c copy -c:s mov_text

# Long enough for its position to be remembered.
make "drive/Long/Long crossing.mkv" -f lavfi -i "$(picture 320x180 10)" "${SILENCE[@]}" -t 420 -c:v libx264 \
    -preset veryfast -pix_fmt yuv420p -c:a aac -b:a 32k
