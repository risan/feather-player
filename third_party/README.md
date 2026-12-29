# FFmpeg in Feather Player

Feather Player contains FFmpeg, which is licensed under the LGPL 2.1 or later. You may change FFmpeg
and use your own version in the player.

| Library | License |
| --- | --- |
| FFmpeg 9.1 (commit `8cae55430ea9` of the release branch) | LGPL 2.1 or later |
| dav1d | BSD 2-Clause and ISC |
| zlib | zlib |
| bzip2 | bzip2 |
| liblzma | 0BSD |

## Build it

You need Windows 10 or later, Rust, and the C++ Build Tools of Visual Studio 2022. In PowerShell:

```powershell
scripts\build-ffmpeg.ps1
cargo build --release --locked
```

The first command downloads the sources and tools in fixed versions and checks them. It puts the
libraries, headers and license texts into `third_party\ffmpeg-static`. The second one links them into
`target\release\feather-player.exe`.

## Change it

- `ports/ffmpeg/portfile.cmake` names the source code. To change the code, put a patch file next to it
  and add `PATCHES your.patch` below `SHA512`. To use another version, change `REF` and `SHA512`.
- `ports/ffmpeg/build.sh` holds the options of FFmpeg.
- `ports/dav1d` is there because vcpkg does not have this version of dav1d yet. The other libraries come
  from the commit of vcpkg that `scripts/build-ffmpeg.ps1` names.

Then run both commands again. The script notices the change and builds FFmpeg anew.

You can also build FFmpeg in your own way: put static libraries made with `/MT` into
`third_party\ffmpeg-static\lib` and the headers into `include`, then run the second command.
