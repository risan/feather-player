# Maintaining Feather Player

A native Windows video and audio player in Rust, with a C layer over FFmpeg in `native/`. Low memory is
the main goal: read `.works/player/progress.md` before you change how anything is drawn or loaded.

## Build and test
```powershell
scripts\build-ffmpeg.ps1                    # once, about 9 minutes
cargo build --release --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked -- --test-threads=2     # needs media/, made by scripts/make-media.sh in WSL
scripts\drive.ps1                           # every control, about 7 minutes, on a quiet PC
scripts\film.ps1                            # picture subtitles, chapters, moved sound, saved pictures, 1 minute
scripts\system.ps1                          # media controls, screen reader, on top, repeat, 20 seconds
scripts\update.ps1                          # an update from one build to the next, with a local server
scripts\measure.ps1                         # memory and start time, on a quiet PC
```

CI runs the format, the lints and the tests that need no films.

## Rules
- No test, script or self-test may ask GitHub for updates.
- Installed copies trust only `PUBLIC_KEY` in `src/update.rs`. A change of it, of the names of the files,
  of the tag format `v1.2.3`, of the signed comment `feather-player 1.2.3`, of the lines of `--update` or
  of the arguments of `--resume` cuts them off from updates.
- Never install a program before its signature and its version are checked.

- A plugin's answer comes from the web: it may name web addresses, never files. `docs/plugins.md` is the
  promise to people who wrote one, so version 1 of the question and the answer must keep working.

## Release
1. Raise the version in `Cargo.toml`, `Cargo.lock` and `CHANGELOG.md`, and merge that with green checks.
2. On a quiet PC, on that commit: `scripts\build-release.ps1`, then every test and script above. A plain
   `cargo build --release` puts the folders of this PC into the program, and `sign.ps1` refuses it.
3. `scripts\sign.ps1 -Key <secret key>` signs the program and collects the files of the release.
4. Make a draft release with the tag `v1.2.3` on that commit and attach all of these files. The FFmpeg
   source and the notices belong to it: its license asks for them. Publish it only when it is complete,
   because installed copies look at the latest release.
5. Raise the version in `site/public/index.html` and merge that, which publishes the homepage. Not earlier,
   or the page names a version that nobody can download. Then let an older copy update itself.

## Homepage
`site/public` is the homepage, and any local web server can show it as it is. `build.mjs` puts its styles
and scripts into the page, so that nobody gets a mix of two versions during a deploy, and a Cloudflare
Worker serves the result at https://feather.risanb.com. A push to `main` that changes `site/` deploys it
by itself: Cloudflare runs `npm run build` in `site` and publishes `dist`. So do not deploy by hand: wait
for the check "Workers Builds: feather-site" and look at the live page. Before a merge, `npm ci` and `npm
run check` in `site` build it and do a dry run. `player.js` draws the player and `film.js` its film: keep
them like the program. `page.js` moves the rest: the tour, the memory dots, the keyboard and the strips
of film. `laptop.js` draws the laptop of the keyboard part with three.js. It has no state: it shows what
the flat scene in the page shows. The page loads it late, and keeps the flat scene where 3D is slow, does
not work or is not built, as on a plain local server. Keep the numbers true to `measure.ps1`. The icon is
`assets/logo.svg`; for 32 pixels and less, `assets/logo-small.svg`. A new one also goes into both `.ico`
files, `favicon.svg` and `apple-touch-icon.png`.
