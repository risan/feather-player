<p align="center">
  <img src="assets/logo.svg" width="112" height="112" alt="Feather Player logo">
</p>

<h1 align="center">Feather Player</h1>

<p align="center">
  A light video and music player for Windows.<br>
  Plays music in about 8 MB of memory.
</p>

<p align="center">
  <a href="https://github.com/risan/feather-player/releases/latest/download/feather-player.exe"><b>Download for Windows</b></a> &nbsp;|&nbsp;
  <a href="https://feather.risanb.com">Website</a> &nbsp;|&nbsp;
  <a href="CHANGELOG.md">Changelog</a>
</p>

![Feather Player showing a film, with its controls](docs/screenshot.webp)

## Get started

1. **[Download feather-player.exe](https://github.com/risan/feather-player/releases/latest/download/feather-player.exe)** and put it in a folder that you will keep. There is nothing to install.
2. **Open it** and drop a file or a folder on the window, or press **Ctrl+O**.
3. To open files with a double click, right click the window and choose **Offer Feather in "Open with"**. Then right click a file in Explorer, choose **Open with**, then **Choose another app**, pick **Feather Player** and press **Always**.

You need 64-bit Windows 10 or 11.

<details>
<summary>Windows shows a warning</summary>

**"Windows protected your PC"** appears because the program has no paid certificate. Choose **More info**, then **Run anyway**. To check the file first, run `Get-FileHash .\feather-player.exe` in PowerShell and compare the result with [SHA256SUMS.txt](https://github.com/risan/feather-player/releases/latest/download/SHA256SUMS.txt).
</details>

## What it does

- **Plays nearly any file** with the decoders of FFmpeg, and lets the graphics card do the work where it can: H.264, HEVC, VP9 and AV1.
- **Subtitles** in SRT, ASS and WebVTT, inside the file or beside it, with a shift for those that come too soon or too late. Those that are pictures, as on a Blu-ray or a DVD, show too.
- **Chapters** are marked on the seek bar, with their names.
- **Sound tracks and subtitles** change without a break. Sound that is late, as with some wireless headphones, can be moved.
- **Saves the picture** that shows as a PNG file.
- **The files of the folder** are the list. Music goes on to the next song by itself, and a file or the folder can repeat.
- **Media keys** work while another program is in front, and the media panel of Windows shows the title and the cover.
- **Always on top**, for a film beside your work.
- **Screen readers** can read and use every control.
- **Links**: copy the address of a video or music file on the web and press **Ctrl+V**. [Plugins](docs/plugins.md) can teach it the links of more sites.
- **Picks up again** where you stopped in a long film.
- **Speed** from 0.5 to 2 times, with the voices at their own pitch.
- **Damaged files** play as far as they can, and a clear message says what is wrong.

It does not play live streams or playlists from the web, or the menus of a DVD or Blu-ray. It does not show the styles of ASS yet.

## Keys

| Keys | Action |
| --- | --- |
| Space or K | Play or pause |
| Left, Right | Jump 5 seconds (with Ctrl: 60) |
| Home, End | Go to the start, or 5 seconds before the end |
| 0 to 9 | Go to that tenth of the file |
| Up, Down, or the wheel | Volume |
| M | Mute |
| F, F11 or a double click | Full screen |
| N, P | Next and previous file (with Shift: chapter) |
| `,` `.` | One picture back or on (pauses first) |
| `[` `]` | Slower or faster (Backspace: normal) |
| S, A | Next subtitles, next sound track |
| T | Menu of sound and subtitles |
| G, H | Subtitles earlier or later (with Shift: the sound) |
| L | Files in the folder |
| R | Repeat the file, then the folder, then off |
| Ctrl+S | Save the picture in `Pictures\Feather Player` |
| Ctrl+T | Always on top |
| Ctrl+O | Open a file |
| Ctrl+V | Play the copied link |
| Ctrl+W | Close the window |
| F1 or `?` | Show the keys |

## Good to know

- **Updates** are looked for once a day by asking GitHub. Nothing else is sent, unless you open a link: then your plugins get the link, and Feather Player asks the server of the file for it. When there is one, a button appears in the title bar. Feather Player installs it only when you click, and only if it is signed with the key of Feather Player. Turn the check off in the right click menu.
- **What it remembers** (volume, window, and the last 50 files with their place) is one text file in `%LOCALAPPDATA%\Feather Player`. That file never leaves your PC.
- **The registry** stays as it is until you choose **Offer Feather in "Open with"**. Choose it again before you delete the program, to take the entry away.
- **Memory**, measured on one PC with a GeForce RTX 5070 Ti as the private working set: 5 MB while it waits, 7 to 8 MB for music, 46 MB for 1080p video, and 86 to 112 MB for 4K, which changes from run to run. Most of the memory for video belongs to the graphics driver.

## Build from source

You need Rust with the MSVC toolchain and the Visual Studio Build Tools with C++. In PowerShell:

```powershell
.\scripts\build-ffmpeg.ps1      # once
cargo build --release --locked
```

The program is `target\release\feather-player.exe`. [AGENTS.md](AGENTS.md) says how to test and release it.

## License

[MIT](LICENSE). The program contains [FFmpeg](https://ffmpeg.org) under the LGPL and other parts that [THIRD-PARTY.txt](THIRD-PARTY.txt) names. You may use your own version of FFmpeg in it: [third_party/README.md](third_party/README.md) says how.
