# Player: progress

## State
- Slice 1 (`feat/playback`) is built. The 20 findings of its external review and the late pictures
  after a seek are fixed.
- Slice 2 (`feat/controls`) is built: everything in `controls.md` that is not marked (3). The 33
  findings of its external review are fixed, except that music after a video does not fit the memory
  limit (see Left open). Slices 3 and 4 are not started.

## Build and check (Windows toolchain, from PowerShell)
- A fresh clone: `scripts\get-ffmpeg.ps1`, then `cargo build --release`.
- Test files: `./scripts/make-media.sh` in WSL (about 3 minutes, `media/` is git-ignored).
- `cargo test --locked -- --test-threads=2`. `tests/damaged.rs` opens windows for about 40 s.
- `wren --self-test media\sync_1080p.mkv --seconds 60 --seeks 20`. Exit 0 pass, 1 fail, 2 cannot play.
  It passes only with picture, sound, a sound card, the full time and pictures the display reported.
  Music or a video without sound therefore ends with 1; `reasons=` says why. `--speed 1.5` tests
  another speed; the 40 ms are then measured in the viewer's time.
- `scripts\measure.ps1` needs a release build.
- `scripts\drive.ps1` needs a release build and takes about 4 minutes. It posts messages to Wren's own
  window and asks it for its state with the window message `Wren.Query`. Keep the mouse away from the
  window. `-Shots <folder>` writes pictures of the window.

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
- The display's statistics only name the latest present. A redraw of the controls right after a
  picture hides that picture's report, so a later present counts as proof of it (`Display::reported`).
- `TrackMouseEvent` says at once that the mouse left, unless the real pointer is over the window.
  Posted mouse moves therefore need a posted `WM_MOUSELEAVE` to leave again. A posted move over the
  title bar does not last either, so `drive.ps1` cannot prove that the controls stay there.
- A media key that is posted as `WM_KEYDOWN` does not become `WM_APPCOMMAND`. Wren maps the keys.
- `drive.ps1` asks what the latest present drew (`Renderer::drawn`), not what the window wanted.
- The self test must not ask whether its file is a folder: asking opens a named pipe.
- The sync test fails now and then while other programs use the graphics card or the processor:
  `Present` then blocks for up to 280 ms. Run it on a quiet machine.

## Shape
- `native/media.c`: demux, packet queues, decode, seek, resample, speed, tags, cover. One thread owns it.
- `src/player.rs`: the shared state and the decode thread. `src/audio.rs`: the time keeping thread
  (WASAPI, or the performance counter with no sound). `src/render.rs`: the only user of the swap chain,
  with `src/paint.rs` (Direct2D) for everything but the picture.
- `src/window.rs` with `window/mouse.rs` and `window/commands.rs`: the UI thread. It gives the renderer
  a `View`. Both ask `src/layout.rs` where things are. `window/ui.rs` holds what mouse and keyboard
  hold, and `Ui::settle` is the one place that drops it when the file, list or size changes. `frame.rs`
  title bar and size, `shell.rs` dialog, drop, menu and Explorer, `playlist.rs` folder order,
  `folder.rs` the thread that reads folders, `input.rs` keys.

## Measured on 2026-12-26 (RTX 5070 Ti, 143 Hz, 125 % scaling, private working set), slice 2
- Start to a visible window: 27 ms median, 32 ms worst.
- Memory: empty 15.1 MB, MP3 18.9, FLAC 18.4, MP3 with a 3500 px cover 19.0, a folder of 10,000 names
  19.6, music after a video 28.1, 1080p 44.5, 4K 87 to 99, 1080p on the processor 70.6.
- Self-test, 60 s with 20 seeks, largest difference: 1080p 7.1 ms, 4K 11.8 ms.
- `drive.ps1`: 179 of 179. Its last part runs the self-test for 30 s with the list scrolling and the
  controls fading, also at 1.5x and 2x. One run at 1080p had a first picture after a seek at 35 ms of
  the 40: it is now held to the latest moment that it can have been shown, not to a guess.
- Seen once, right after a build, and not again: a seek that took 15 s, with the sound running dry.
  Read through the waits that could do it (locks, queue limits, held sound): each one ends within
  about a second, so no cause is known. The 1.2 s of p99 and the 103 underruns of that run point at
  the whole PC being busy.

## Left open
- Music after a video stays at 28 to 29 MB, over the 20 MB of AC3. Music alone is 19. What the video
  drew with is released, and a new graphics device only gets it to 26 MB. The rest stays in the process
  (driver and FFmpeg libraries, freed memory that Windows keeps resident).
- A folder of 10,000 names leaves 0.4 MB to the limit.
- One thread reads folders. A lost network folder delays every later listing, not the window.
- Not driven, because it needs a real mouse or changes the PC: dragging the window by the picture, "Show
  in Explorer", the snap layouts themselves (only that Windows is told where the button is), dragging an
  edge, a taskbar that hides itself, animations turned off, moving between screens of different scaling.
- Never run: Windows 10 (the older icon font), a scaling of 150 %.
- Video that is rotated by its metadata (phones) is shown unrotated. Interlaced video is not deinterlaced.
- Not tested on real hardware events: switching or removing the sound device, a PC with none, a
  reset of the graphics driver (only its message, posted by hand, WM_APP), HDR colours, moving the
  window by hand while it plays.
- A decoder on the processor that is slower than real time does not skip pictures to catch up.
- The path for a picture that the card cannot draw has never run.
- A file whose timestamps jump far ahead for sound and picture together (joined TS recordings) plays
  silence for the length of the jump. Not seen, read from the code. Fix it in slice 3 at the latest.
