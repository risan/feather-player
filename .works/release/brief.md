# Release: one file, updates with one click, homepage
Goal: anyone can download one `feather-player.exe`, run it, and later update it with one click.
Risk: high (security: the app downloads and starts a program)

## Criteria
- R1 One `feather-player.exe` runs on a PC with nothing else installed: no DLLs beside it and no Visual
  C++ runtime. Proven by `dumpbin /dependents` and a run from an empty folder.
- R2 It plays everything that it played with the full FFmpeg DLLs. Proven by the whole test suite,
  `drive.ps1`, and a comparison of the lists of decoders, demuxers and parsers.
- R3 Memory and start time stay as they are in `../player/progress.md` (at most 1 MB more private memory
  in each row). Proven by `measure.ps1`.
- R4 The app looks for a newer release on GitHub once a day, and on request. It installs only a program
  whose signature fits the built-in key and whose signed version is newer than its own. Proven by tests
  with a local server and a test key: a good update, a changed program, a wrong key, an old version, a
  signature of another version, a cut download, a folder that cannot be written.
- R5 One click downloads the update and puts it in place. One more restarts the app, with the same file
  at the same place. It never interrupts a film. Proven by a driven run from one build to the next.
- R6 A user can turn the daily check off. Tests, scripts and self-tests never reach GitHub.
- R7 The updater leaves no memory behind in the player: the check and the download run in a process of
  their own that ends. Proven by `measure.ps1` with a check that has run.

## Decisions
- One program file, FFmpeg linked into it, as DBFinch and AiUsage do: an update is one rename. (agent)
- Updates follow DBFinch: the release has `feather-player.exe`, `feather-player.exe.minisig` and
  `SHA256SUMS.txt`. The signed comment is `feather-player 1.2.3`, the tag `v1.2.3`. The key is kept
  outside the repository. (agent)
- Check on by default, install only on a click. (the user asked for both)
- WinHTTP for the download: it is part of Windows. (agent)
- Name `Feather Player`, address feather.risanb.com. (user)
- Public repository `risan/feather-player` under the MIT license; FFmpeg stays LGPL. Not created before
  the user says yes. (agent)
- Out of scope: an installer, code signing with a certificate, file types.

## Slices
1. `feat/rename`: the new name
2. `feat/ffmpeg`: our own small static FFmpeg (after: 1)
3. `feat/update`: updates (after: 1)
4. `feat/site`: icon, licenses, readme, homepage, release (after: 2, 3)
