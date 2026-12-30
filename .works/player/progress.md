# Player: progress

## State
- Slice 1 (`feat/playback`) is built. The 20 findings of its external review and the late pictures
  after a seek are fixed.
- Slice 2 (`feat/controls`) is built: everything in `controls.md` that is not marked (3). The 33
  findings of its external review are fixed.
- Slice 3 (`feat/tracks`) is built: `tracks.md` and the items marked (3). On top of it, `feat/memory`
  keeps music off the graphics driver. One external review covered both: 19 of its 23 findings are
  fixed and 4 rejected. Slice 4 is not started.

- Slice 3 of `../release/brief.md` (`feat/update`) is built: updates. The findings of its external review are fixed or rejected.
- 0.2.0 is an audit of all of it: less work for the processor, a smaller set of tests, the newest libraries, a sheet of the
  keys, the volume as a number, a check for updates that always answers, a new icon and a new homepage.
- 0.3.0 adds what Windows sees of Feather: the media controls, screen readers, always on top and "Open with", and repeat.

## Build and check (Windows toolchain, from PowerShell)
- A fresh clone: `scripts\build-ffmpeg.ps1` (about 7 minutes with 6 compilers), then `cargo build --release`.
  The libraries are in `third_party/ffmpeg-static`. Another worktree can copy that folder.
- Test files: `./scripts/make-media.sh` in WSL (about 3 minutes, `media/` is git-ignored).
- `cargo test --locked -- --test-threads=2`. About 35 s, half of it the windows of `tests/damaged.rs`.
- `feather-player --self-test media\sync_1080p.mkv --seconds 60 --seeks 20`. Exit 0 pass, 1 fail, 2 cannot play.
  It passes only with picture, sound, a sound card, the full time and pictures the display reported.
  Music or a video without sound therefore ends with 1; `reasons=` says why. `--speed 1.5` tests
  another speed; the 40 ms are then measured in the viewer's time.
- `scripts\measure.ps1` needs a release build.
- `scripts\drive.ps1` needs a release build and takes about 7 minutes. It posts messages to Feather's own
  window and asks it for its state with the window message `FeatherPlayer.Query`. Keep the mouse away from the
  window. `-Shots <folder>` writes pictures of the window.
- `scripts\update.ps1` drives an update from one build to the next in about 4 minutes, with its own server
  and key. Its two builds have the cargo feature `test-update`, which takes the address, the key and the
  version from `FEATHER_TEST_*` at build time. Both drive scripts and `measure.ps1` share `scripts\window.ps1`.
- No test or script may reach GitHub. With `FEATHER_DATA` set, or in a self test, a normal build refuses to
  ask, also from the menu (`may_ask` in `src/update.rs`).
- `scripts\sign.ps1 -Key <file>` signs `target\release\feather-player.exe` for a release. It refuses a
  build with another key or version than the source, or one that needs the Visual C++ runtime.
- Feather remembers in `%LOCALAPPDATA%\Feather Player\memory.txt`. `FEATHER_DATA` (a full path) names another folder;
  set to anything else, nothing is remembered. `drive.ps1` and `measure.ps1` set it to a folder under
  `target`, and the self test remembers nothing. Set it too when you try a build by hand.

## Facts that cost time
- FFmpeg is linked in statically. `third_party/README.md` tells how it is built, `tests/formats.rs`
  what our build leaves out. A test that calls FFmpeg itself needs `use feather_player as _;`, or the
  libraries are not linked.
- Microsoft's headers have no `S_IFIFO`. Without the one in `build.sh`, FFmpeg takes a pipe for a file that
  can seek.
- MSYS2 has a `link.exe` that is not the linker, so `portfile.cmake` puts the compiler's folder first.
- `build.rs` treats C warnings as errors: an undeclared FFmpeg function returns a cut pointer and
  crashes (seen with `av_asprintf`).
- AV1 needs FFmpeg's own `av1` decoder for D3D11VA. The default one for AV1 is libdav1d, on the processor.
- Whether the card takes a file is only known after one decoded picture, so `feather_open_video` probes.
- The graphics driver takes 10 MB as soon as a device is made for it. So `Gpu::new(false)` draws music
  and the empty window with WARP, Windows' own renderer on the processor (0.4 to 0.8 % of one core).
  The name of the file picks the device. A wrong name is put right once the file is open: `give_card`
  opens it again with the card, `drop_card` only changes the renderer.
- WARP refuses to be made with `VIDEO_SUPPORT`. Asked for it, Feather did not start on a PC without a card.
- A window takes a new swap chain only once the old one is really released: clear and flush the context.
- After a video the driver gives its memory back within about 10 s, not at once. `measure.ps1` waits.
- An `io_open` callback on the outer demuxer does not reach the concat demuxer, which opens its own
  contexts. They inherit the format and protocol lists (`open_input` in `native/media.c`).
- Only the containers in `FORMATS` (`native/media.c`) can be opened. A new file type goes there.
- A seek on a file that cannot move (a pipe) is reported as done by some demuxers, so it is checked.
- The sound waits until the display reports the first picture after a seek. Starting it before put
  the picture up to 49 ms behind at 4K.
- FFmpeg's `noise` filter only damages packets when copying from a finished file.
- Right after opening, the display can report nothing for several presents. The sound then started without the
  report, up to 60 ms before the picture was proven. `Display::lost_first` presents it again until it is.
- The display's statistics only name the latest present. A redraw of the controls right after a
  picture hides that picture's report, so a later present counts as proof of it (`Display::reported`).
- `TrackMouseEvent` says at once that the mouse left, unless the real pointer is over the window.
  Posted mouse moves therefore need a posted `WM_MOUSELEAVE` to leave again. A posted move over the
  title bar does not last either, so `drive.ps1` cannot prove that the controls stay there.
- A media key that is posted as `WM_KEYDOWN` does not become `WM_APPCOMMAND`. Feather maps the keys.
- `drive.ps1` asks what the latest present drew (`Renderer::drawn`), not what the window wanted.
- The self test must not ask whether its file is a folder: asking opens a named pipe.
- The real pointer rests somewhere on the screen. A menu that opens under it takes its highlight from
  it, so `Right-Click` moves the window away first.
- A click that opens a dialog must be posted: the dialog runs inside the click, so a sent one does
  not return.
- A window size only counts as the user's own after `WM_SIZING`, so `drive.ps1` sends that message.
- The sync test fails now and then while other programs use the graphics card or the processor:
  `Present` then blocks for up to 280 ms. Run it on a quiet machine.

- `WinHttpQueryHeaders` gives the status only as a number of 32 bits, not of 64 (error 12154).
- A program that was renamed while it runs still finds itself under its old name, which is the new program
  after an update. So the process that a window starts for updates can be newer than the window. Its
  arguments and lines (`Answer` in `src/update.rs`), and those of `--resume` (`src/window/update.rs`), are
  shared by two versions: do not change what they mean.
- The threads of the player only wake each other when there is something to do. The decoder wakes the renderer for a
  picture after none, and each round until the first one is seen (`Decoder::wake`). The renderer wakes the decoder when
  it took a picture, the sound thread when less than 0.4 s of sound is left. A new reason to wait needs its own signal.
- A right click on a recent file has its own menu, so a script that wants the other one clicks beside them.
- Windows replaces a running program in one step (`fs::rename`) only if it has a second name, so an update
  first makes a hard link. exFAT has none: there it takes two renames, and a power cut between them leaves
  only `<name>.feather-update-1.2.3.old.exe`. Files with `.feather-update` in their name are deleted.
- `WaitForInputIdle` also returns success for a program that is just ending, so `is_up` looks once more.
- Installed copies trust only `PUBLIC_KEY` in `src/update.rs`. Changing it, the names of the release files,
  the tag `v1.2.3` or the signed comment `feather-player 1.2.3` cuts them off from updates.

- The media controls cost 0.7 to 1 MB while something plays: libraries of Windows and up to 7 of its threads, some of which end
  after 40 s. They are made with the first file, never for the empty window or the self-test. The cover goes to them as a BMP
  written straight into their stream, because an encoder would cost more.
- UI Automation is loaded late and only when a program asks for the elements of the window (`WM_GETOBJECT`). A screen reader
  adds about 2 MB. Its calls come on the UI thread, also while Feather waits in a call to Windows: `src/window/access.rs`
  borrows nothing for writing there, and what an element is told to do waits for a message.
- Windows makes a window topmost only when it is in front, and reports no error otherwise.
- `scripts\system.ps1` checks all of this from outside in 20 s. It leaves "Open with" out, because that is the registry of the
  user. `SHAssocEnumHandlers` offered the entry when a test put a registry of its own in place of the user's (2026-12-29).

## Shape
- `native/media.c`: demux, packet queues, decode, seek, resample, speed, tags, cover. One thread owns it.
- `src/player.rs`: the shared state and the decode thread (`Decoder`, one round at a time). `src/audio.rs`: the time keeping thread
  (WASAPI, or the performance counter with no sound). `src/render.rs`: the only user of the swap chain,
  with `src/paint.rs` (Direct2D) for everything but the picture. It draws only what looks different from
  the last time (`same_look`), and nothing while the window is minimized.
- `src/paint/`: `controls.rs` title bar and controls, `menus.rs` menus, tooltips and the sheet of the keys,
  `pages.rs` the empty window, music and the list, `subtitles.rs`, and `tools.rs` colours, fonts and shapes.
- `src/window.rs`: the UI thread and its messages. It gives the renderer a `View`. Both ask `src/layout.rs`
  where things are. `window/files.rs` opens and plays files, and recovers the graphics card,
  `window/commands.rs` does what keys and controls say, `window/mouse.rs` the mouse, `window/menus.rs` the
  tracks menu and the right click menus, `window/query.rs` answers `drive.ps1`. `window/ui.rs` holds what
  mouse and keyboard hold, and `Ui::settle` is the one place that drops it when the file, list or size changes. `frame.rs`
  title bar and size, `shell.rs` dialog, drop, menu and Explorer, `playlist.rs` folder order,
  `folder.rs` the thread that reads folders, `input.rs` keys. `window/access.rs` is what a screen reader sees,
  `overlay.rs` the media controls of Windows, `openwith.rs` the entry in "Open with".
- `src/subtitle.rs`: the parser of SRT, ASS, WebVTT and mov_text (our own, no FFmpeg subtitle
  decoder). `src/tracks.rs`: names of tracks and which one is on. `src/memory.rs`: what is remembered,
  and the thread that writes it. Subtitle files are read on threads of their own.
- `src/update.rs`: finds, checks and installs a release, in a process of its own (`feather-player --update
  check` or `install`) that says what happens on its output and ends when the player does. It also has
  the player's side of that, and `update.txt`, which holds the time of the last check. `src/http.rs`:
  WinHTTP. `src/window/update.rs`: the button, the menu items and the restart.

## Measured on 2026-12-26 (RTX 5070 Ti, 143 Hz, 125 % scaling, private working set)
- Start to a visible window: 22 to 27 ms median, 27 to 37 ms worst.
- Memory, with 50 remembered files: empty 4.4 MB, MP3 7.9, FLAC 7.3, MP3 with a 3500 px cover 7.9, music
  named MP4 10.6, a folder of 10,000 names 9.8, music after a video 10.5, 1080p 49.7, 4K 89.5, 1080p on
  the processor 72.8. Before `feat/memory`: empty 15.2, MP3 18.6, music after a video 29.5.
- A check for updates leaves 0.1 to 0.4 MB in an empty window, and the update itself 0.3 MB more. The
  updater made the program 0.2 MB larger.
- With FFmpeg linked in statically (one file of 18.1 MB): empty 4.4 MB, MP3 6.4, FLAC 5.9, big cover 6.4,
  music named MP4 8.7, 10,000 names 8.5, music after a video 8.8, 1080p 45.9, 4K 85.7, 1080p on the
  processor 69.2. Start 24 ms median, 32 ms worst. Decoding on the processor is as fast as with the
  DLLs, and 80 sample files in as many formats decode to the same pictures and sound.
- All parts joined (18.4 MB file, `drive.ps1` 280 of 280, `update.ps1` 90 of 90): empty 4.6 MB, MP3 6.6, FLAC 6.0,
  big cover 6.7, music named MP4 9.1, 10,000 names 8.2, music after a video 8.8, 1080p 46.0, 4K 97.8, 1080p on
  the processor 69.2. Start 22 to 25 ms median, 33 ms worst.
- 0.2.0 on 2026-12-29 (`drive.ps1` 312 of 312, `update.ps1` 98 of 98), with 0.1.0 on the same day in brackets: empty 4.9 MB (4.9),
  MP3 7.1 (7.0), FLAC 6.4 (6.3), big cover 7.5 (7.2), music named MP4 9.1 (9.5), 10,000 names 8.9 (9.1), music after a video 9.0
  (9.1), 1080p 46.3 (46.5), 4K 85.9 (86.1), 1080p on the processor 71.6 (69.5). Start 20 to 31 ms median (24).
- 0.3.0 on 2026-12-29: empty 4.9 MB, MP3 8.0, FLAC 7.0, big cover 8.3, music named MP4 10.1, 10,000 names 10.1, music after a
  video 10.0, 1080p 46.5, 4K 88.7. Start 25 to 30 ms median. After a minute an MP3 is at 7.8 MB, with 0.2.0 at 7.2.
- Processor, share of one core: a moving mouse over music 0.6 to 1.3 % (9 to 14), music 0.6 (0.6 to 0.9), 1080p 1.3 to 2.5 (1.3 to
  1.9), a minimized video 0 to 2.2 (2.2 to 4.4). Context switches with 1080p: 779 a second (1150).
- 4K jumps by 12 MB from run to run, from 86 to 112, with the DLLs too (77 to 102): the graphics driver keeps up to three
  upload blocks of that size and frees them when it likes.
- Self-test, 25 s with 20 seeks, largest difference: 1080p 6 to 37 ms, 4K 21 to 29 ms.
- With a decoder that takes 45 ms more for each picture of 33 ms (`--slow 45`), the picture is at most
  190 to 330 ms late. It gets there where the file has few pictures that nothing else needs.
- Seen once, right after a build, and not again: a seek that took 15 s, with the sound running dry.
  Read through the waits that could do it (locks, queue limits, held sound): each one ends within
  about a second, so no cause is known. The 1.2 s of p99 and the 103 underruns of that run point at
  the whole PC being busy.
- Seen once: the close button did not end Feather within 5 s in `drive.ps1`. 169 closes after that worked.
  A failed check now says whether the window is still there or only the process.

## What 0.5.0 costs
- Measured by turns with 0.4.1, on the same files: no difference in memory or processor time (1080p 47 MB and
  about 4 % of a core). A 1080p film with a picture subtitle on and a saved picture: 51 MB instead of 49.
- The render thread spends 2 to 3 ms on a saved picture of 1920x800, and about 20 ms in 4K, mostly to make the
  video processor. Another thread could only do that with one more surface of the decoder for every film.

## Decided by the user for the first release
- AVS3 video stays out: a rare format that needs one more library.
- The folders of the PC stay out of the program: `scripts\build-release.ps1`, a setting in FFmpeg's `build.sh`,
  and a check in `scripts\sign.ps1`.

## Left open
- For slice 5: `src/languages.txt` was made from the iso-codes package (LGPL 2.1 or later). Name it in
  the notices, next to FFmpeg.
- Music right after a video is at about 25 MB for the first seconds, until the driver lets go.
- The driver keeps a buffer for each picture that the card has not decoded yet. After a jump that was 65 MB
  (1080p from 45 to 112, 4K to 148) for 6 s, so `hold_back` in `native/media.c` waits for the card. Seen with
  a wait of 5 ms for each picture; limits on frames in flight with D3D11 event queries did nothing, because
  those do not wait for the video engine. Reading a corner of the picture does.
  It waits only before the place of the jump. `skip_to_target` leaves out what nobody sees on the way: a 4K jump
  takes 186 ms instead of 325, and 1080p H.264 48 instead of 77.
- Memory with a video is the driver's own: fewer surfaces, a smaller probe and a trim gave nothing.
- After a jump back of the timestamps the length is not known. A seek past a join reads on from
  before it. A joined TS file also says "Parts of this file are damaged".
- One thread reads folders. A lost network folder delays every later listing, not the window.
- Not driven, because it needs a real mouse or changes the PC: dragging the window by the picture, "Show
  in Explorer", the snap layouts themselves (only that Windows is told where the button is), dragging an
  edge, a taskbar that hides itself, animations turned off, moving between screens of different scaling.
- Never run: Windows 10 (the older icon font), a scaling of 150 %.
- Mirrored video stays mirrored. Interlaced video with the bottom field first has no test file.
- Not tested on real hardware events: switching or removing the sound device, a PC with none, a
  reset of the graphics driver (only its message, posted by hand, WM_APP), HDR colours, moving the
  window by hand while it plays.
- A PC without a graphics card was only simulated: music plays, a video plays its sound and says that
  the picture cannot be shown.
