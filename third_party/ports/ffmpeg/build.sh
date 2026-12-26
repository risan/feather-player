#!/usr/bin/bash
# Builds FFmpeg in the current folder. portfile.cmake calls it.
set -euo pipefail

source=$1
prefix=$2
installed=$3
jobs=$4

# Every decoder, demuxer, parser and bitstream filter stays, so that Feather plays what a full FFmpeg
# plays. No GPL and no nonfree parts.
# -d1trimfile keeps the folders of this PC out of the names of source files, which end up in the program.
# Without S_IFIFO, which Microsoft's headers call _S_IFIFO, FFmpeg takes a pipe for a file that can seek.
"$source/configure" \
    --prefix="$prefix" \
    --toolchain=msvc \
    --target-os=win64 \
    --arch=x86_64 \
    --enable-static \
    --disable-shared \
    --disable-autodetect \
    --disable-debug \
    --disable-doc \
    --disable-programs \
    --disable-avdevice \
    --disable-network \
    --disable-encoders \
    --disable-muxers \
    --disable-filters \
    --disable-protocols \
    --enable-filter=atempo \
    --enable-protocol=file \
    --enable-d3d11va \
    --enable-w32threads \
    --enable-zlib \
    --enable-bzlib \
    --enable-lzma \
    --enable-libdav1d \
    --pkg-config="$PKG_CONFIG" \
    --extra-cflags="-d1trimfile:$(cygpath -m "$PWD")/ -MT -Gy -Gw -DS_IFIFO=_S_IFIFO -I$installed/include" \
    --extra-ldflags="-libpath:$installed/lib"

# This text ends up in the program, and it names folders of this PC.
sed -i -E 's/^(#define FFMPEG_CONFIGURATION) .*/\1 "see third_party\/ports\/ffmpeg\/build.sh"/' config.h

make -j"$jobs"
make install
