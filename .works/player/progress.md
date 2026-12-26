# Player: progress

## State
- Slice 1 (`feat/playback`) is built. Slices 2 to 4 are not started.
- Not yet done for slice 1: the external review of the diff.

## Build and check (Windows toolchain, from PowerShell)
- A fresh clone: `scripts\get-ffmpeg.ps1`, then `cargo build --release`.
- Test files: `./scripts/make-media.sh` in WSL (about 3 minutes, `media/` is git-ignored).
- `cargo test --locked -- --test-threads=2`. `tests/damaged.rs` opens windows for about 30 s.
- `wren --self-test media\sync_1080p.mkv --seconds 60 --seeks 20`. Exit 0 pass, 1 fail, 2 cannot play.
  Redirect its output: wren.exe has no console of its own.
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

## Shape
- `native/media.c`: demux, packet queues, decode, seek, resample. One thread owns it.
- `src/player.rs`: the shared state and the decode thread. `src/audio.rs`: the time keeping thread
  (WASAPI, or the performance counter with no sound). `src/render.rs`: the only user of the swap chain.
- Slice 2 draws its controls in `src/render.rs` (`Text`, Direct2D on the back buffer).

## Measured on 2026-12-26 (RTX 5070 Ti, private working set)
- Start to a visible window: 26 ms median, 42 ms worst.
- Memory: empty 1.0 MB, MP3 17.8, FLAC 17.3, 1080p 44.6, 4K 87.3, 1080p on the processor 70.7.
- Self-test, largest difference in 60 s: 1080p 6.4 ms, 4K 4.3 ms. With 20 seeks: 7.8 and 23.8 ms.

## Left open
- Video that is rotated by its metadata (phones) is shown unrotated. Interlaced video is not deinterlaced.
- Not tested on real hardware events: switching or removing the sound device, a PC with none, a
  reset of the graphics driver (only its message, posted by hand, WM_APP), HDR colours, moving the
  window by hand while it plays.
- A decoder on the processor that is slower than real time does not skip pictures to catch up.
- The first pictures after a seek in 4K can be late: 24 to 34 ms in runs so far (limit 40 ms).
- The path for a picture that the card cannot draw has never run.
