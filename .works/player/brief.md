# Feather Player, a small media player for Windows
Goal: a fast, light and good-looking video and audio player, a successor to Media Player Classic.
The user chose the name. It was called Wren before.
Risk: normal

## Criteria
- AC1 H.264, HEVC 10-bit, VP9 and AV1 files play on the graphics card, and other formats fall back to
  the processor. Proven by an integration test that decodes a generated file of each kind.
- AC2 Sound and picture stay within 40 ms of each other for 60 s, and after 20 seeks. Proven by the
  clock log of `feather-player --self-test`.
- AC3 Private working set is 20 MB or less with an empty window and while music plays. Proven by
  `scripts/measure.ps1`. Video has no fixed limit: the script reports it for 1080p and 4K.
- AC4 The window is on screen within 200 ms of a warm start. Proven by `scripts/measure.ps1`.
- AC5 Open by dialog, drag and drop, or command line. Play, pause, seek, volume, full screen, speed,
  next and previous file in the folder all work with keyboard and mouse. Proven by `scripts/drive.ps1`.
- AC6 Text subtitles (SRT, ASS as plain text) and track choice for sound and subtitles work. Proven by
  parser unit tests and a driven run.
- AC7 A broken or cut file shows a message and never crashes. Proven by a test over damaged files.

## Measured before the build (RTX 5070 Ti, private working set)
| State | MB |
| --- | --- |
| Window, D3D11, Direct2D text | 16 |
| 1080p H.264 on the graphics card | 48-60 |
| 4K HEVC 10-bit on the graphics card | 113-137 |
| 1080p H.264 on the processor, 1 / 4 threads, not drawn | 26 / 49 |
| 4K HEVC on the processor, 4 threads, not drawn | 283 |

Decoding without drawing still takes 48 MB at 1080p, so most of it belongs to the driver. Do not hide
it by trimming the working set: the pages come back and playback can stutter.

## Decisions
- Rust, with a C layer in `native/` for FFmpeg: this PC has no libclang for bindings, and a small C API
  keeps FFmpeg's structs out of Rust. (agent)
- FFmpeg 9.1, LGPL, as DLLs next to the program. Trim our own build in slice 5. (agent)
- Drawing with the D3D11 video processor and Direct2D on one device. No UI toolkit: it costs more
  memory than the whole goal. (agent)
- WASAPI shared mode. The sound clock leads and the picture follows. (agent)
- Create the D3D11 device only when a window needs it, and the decoder's part only for video. (agent)
- Out of scope: streaming sites, library, casting, plugins, DVD and Blu-ray menus, HDR output (HDR is
  tone mapped by the driver), styled ASS.

- The look and the behaviour of the controls: `design.html` and `controls.md`. (the user left both to the
  agent)

## Slices
1. feather, `feat/playback`: open, decode, sound, picture, clock, seek, keyboard (after: none)
2. feather, `feat/controls`: the designed controls, full screen, playlist of the folder (after: 1)
3. feather, `feat/tracks`: subtitles, track choice, settings, resume (after: 2)
4. feather, `feat/access`: names and states of the controls for screen readers (UI Automation), Windows
   high contrast and text size (after: 3)
5. feather, `feat/release`: see `../release/brief.md` (after: 3)
