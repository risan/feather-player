# Plugins

Feather Player plays the address of a video or music file. The page of a web site is not such a file. A
plugin is a small program that turns the link to a page into the address of the file behind it.

**A plugin is a program like any other.** It can do on your PC what you can do. Only use one that you trust,
and only for videos that you may play this way: the rules of a web site are yours to follow. Feather Player
comes with no plugins.

## Install one

Put its `.exe` into `%LOCALAPPDATA%\Feather Player\plugins`. Take it out again to remove it. Feather Player
starts it only when you open a link.

## Write one

Any language will do. For each link that you open, Feather Player starts the program and writes two lines to
its standard input:

```text
feather-plugin 1
play https://example.com/watch/42
```

The program prints what it found, a line for each thing, and ends:

```text
title The name to show
video https://files.example.com/42.mp4
sound https://files.example.com/42.m4a
```

| Line | Meaning |
| --- | --- |
| `title` | The name to show. It can be left out. |
| `video` | The address of the picture, or of picture and sound in one file |
| `sound` | The address of the sound, when it is separate, or when there is no picture |
| `error` | Why the link cannot be played, in a few words. Feather Player shows it instead of playing. |

- **Print nothing** when the link is not one of yours. Feather Player then asks the next plugin, in the order
  of their names, and plays the link itself when none of them knows it.
- **Addresses** must begin with `https://` or `http://`, hold at most 8,192 bytes, and lead to a whole
  file. Live streams and lists of pieces (HLS, DASH) do not work.
- **Two files** are parts of one film: a picture and the sound that have the same time in their files play
  together.
- **Time**: after 40 seconds Feather Player stops the program, and also all that it started.
- The text is UTF-8, and at most 64 KiB in all. What the program writes to its standard error is not read.
- Ignore lines that you do not know. A later version may send more.
