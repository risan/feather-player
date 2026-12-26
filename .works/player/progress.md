# Player: progress

## State
- Slice 1 (`feat/playback`) is built. The 20 findings of its external review and the late pictures
  after a seek are fixed. Slices 2 to 4 are not started.

## Build and check (Windows toolchain, from PowerShell)
- A fresh clone: `scripts\get-ffmpeg.ps1`, then `cargo build --release`.
- Test files: `./scripts/make-media.sh` in WSL (about 3 minutes, `media/` is git-ignored).
- `cargo test --locked -- --test-threads=2`. `tests/damaged.rs` opens windows for about 40 s.
- `wren --self-test media\sync_1080p.mkv --seconds 60 --seeks 20`. Exit 0 pass, 1 fail, 2 cannot play.
  It passes only with picture, sound, a sound card, the full time and pictures the display reported.
  Music or a video without sound therefore ends with 1; `reasons=` says why.
- `scripts\measure.ps1` needs a release build.

## Facts that cost time
- Cargo 1.100 puts test programs in `target\<profile>\build\<pkg>\<hash>\out`. `build.rs` copies the
  DLLs into OUT_DIR, which Cargo puts on the tests' PATH.
- The `.lib` files of the BtbN download cannot be delay loaded. `build.rs` makes its own from the
  `.def` files with `lib.exe`. Delay loading keeps FFmpeg out of the start and of the empty window.
- `build.rs` treats C warnings as errors: an undeclared FFmpeg function returns a cut pointer and
  crashes (seen with `av_asprintf`).
- AV1 needs FFmpeg's own `av1` decoder for D3D11VA. The default one for AV1 is libdav1d, on the processor.
- Whether the card takes a file is only known after one decoded picture, so `wren_open_video` probes.
- Music memory is 17 to 18 MB of the 20 MB goal. A new library or thread on that path can break AC3.
- An `io_open` callback on the outer demuxer does not reach the concat demuxer, which opens its own
  contexts. They inherit the format and protocol lists (`open_input` in `native/media.c`).
- Only the containers in `FORMATS` (`native/media.c`) can be opened. A new file type goes there.
- A seek on a file that cannot move (a pipe) is reported as done by some demuxers, so it is checked.
- The sound waits until the display reports the first picture after a seek. Starting it before put
  the picture up to 49 ms behind at 4K.
- FFmpeg's `noise` filter only damages packets when copying from a finished file.

## Shape
- `native/media.c`: demux, packet queues, decode, seek, resample. One thread owns it.
- `src/player.rs`: the shared state and the decode thread. `src/audio.rs`: the time keeping thread
  (WASAPI, or the performance counter with no sound). `src/render.rs`: the only user of the swap chain.
- Slice 2 draws its controls in `src/render.rs` (`Text`, Direct2D on the back buffer).

## Measured on 2026-12-26 (RTX 5070 Ti, private working set)
- Start to a visible window: 17 to 22 ms median, 32 ms worst.
- Memory: empty 1.0 MB, MP3 17.5, FLAC 17.1, 1080p 44.4, 4K 87 to 99, 1080p on the processor 70.5.
- Self-test, largest difference in 60 s: 1080p 6.9 ms, 4K 8.2 ms. With 20 seeks: 6.1 and 14.6 ms.
  Two 4K players at once with 20 seeks: 12.2 and 11.8 ms. A seek takes up to 1 s then.

## Left open
- Video that is rotated by its metadata (phones) is shown unrotated. Interlaced video is not deinterlaced.
- Not tested on real hardware events: switching or removing the sound device, a PC with none, a
  reset of the graphics driver (only its message, posted by hand, WM_APP), HDR colours, moving the
  window by hand while it plays.
- A decoder on the processor that is slower than real time does not skip pictures to catch up.
- The path for a picture that the card cannot draw has never run.
- A file whose timestamps jump far ahead for sound and picture together (joined TS recordings) plays
  silence for the length of the jump. Not seen, read from the code. Fix it in slice 3 at the latest.
