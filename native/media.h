// Opens a media file with FFmpeg and hands out pictures and sound.
// FFmpeg's structs stay behind this header. `src/media.rs` mirrors these types.
// One FeatherMedia belongs to one thread.
#pragma once

#include <stdint.h>

typedef struct FeatherMedia FeatherMedia;

enum {
    FEATHER_OK = 0,
    // The stream has no more data.
    FEATHER_END = 1,
    // The queue of the other stream is full: that stream must be read first.
    FEATHER_BLOCKED = 2,
    // The stream cannot be decoded any further. Its packets are dropped from now on.
    FEATHER_FAILED = 3,
    // The caller's check asked to stop. Nothing is lost.
    FEATHER_INTERRUPTED = 4,
};

// What a FeatherCheck answers. It is asked while the calls below work.
enum {
    // The file is being closed: stop everything.
    FEATHER_QUIT = 1,
    // A seek is waiting: stop decoding for the old position.
    FEATHER_SEEK = 2,
};

typedef int32_t (*FeatherCheck)(const void *opaque);

// What feather_seek did.
enum {
    FEATHER_MOVED = 0,
    // The file cannot go there. It is open again at its start.
    FEATHER_AT_START = 1,
    // Nothing more can be read.
    FEATHER_LOST = -1,
};

typedef struct {
    // Seconds, or negative when the file does not say.
    double duration;
    // Seconds that one picture lasts, as far as the file says in advance.
    double frame_duration;
    int32_t has_video;
    int32_t has_audio;
    // The size to show the picture at, with its pixel shape. 0 without one.
    int32_t width;
    int32_t height;
} FeatherInfo;

typedef struct {
    // Release with feather_picture_free. It keeps `texture` or `pixels` alive.
    void *frame;
    // An ID3D11Texture2D array, or NULL when the picture is in `pixels`.
    void *texture;
    int32_t slice;
    // NV12 or P010: `rows` rows of Y, then rows / 2 rows of UV, all `pitch` bytes apart.
    const uint8_t *pixels;
    int32_t pitch;
    int32_t columns;
    int32_t rows;
    // The visible part.
    int32_t left;
    int32_t top;
    int32_t width;
    int32_t height;
    int32_t ten_bit;
    int32_t sar_num;
    int32_t sar_den;
    // 601, 709 or 2020.
    int32_t matrix;
    int32_t full_range;
    // 0 SDR, 1 PQ, 2 HLG.
    int32_t transfer;
    int32_t top_left_chroma;
    // Degrees to turn the picture clockwise to show it upright: 0, 90, 180 or 270.
    int32_t rotation;
    // 0 a whole picture, 1 two fields with the top one first, 2 with the bottom one first.
    int32_t interlaced;
    // It needs no other picture to be decoded.
    int32_t key;
    double time;
    // Seconds that this picture lasts.
    double duration;
} FeatherPicture;

typedef struct {
    // Interleaved, valid until the next call.
    const float *samples;
    // The number of floats: frames times channels.
    int32_t count;
    double time;
} FeatherSound;

enum {
    FEATHER_SOUND = 1,
    FEATHER_SUBTITLE = 2,
};

// A sound or subtitle track.
typedef struct {
    // FEATHER_SOUND or FEATHER_SUBTITLE.
    int32_t kind;
    // A subtitle that is text, not pictures.
    int32_t text;
    int32_t forced;
    int32_t is_default;
    int32_t channels;
    int32_t sample_rate;
    // 0 for a codec that loses information.
    int32_t bits;
    // A static string.
    const char *codec;
    char language[16];
    char title[256];
} FeatherStream;

// A subtitle as the file holds it. `data` is valid until the next call.
typedef struct {
    int32_t stream;
    // Of a text subtitle.
    const uint8_t *data;
    int32_t size;
    double time;
    // 0 when the file does not say.
    double duration;
    // Of a picture subtitle: how many pictures show from now on, where 0 ends the ones before. -1 for
    // text, and for a packet that says nothing about it.
    int32_t pictures;
    // The size of the screen that the pictures have their places on.
    int32_t width;
    int32_t height;
} FeatherSubtitle;

// A picture of the latest subtitle, valid until the next one.
typedef struct {
    int32_t left;
    int32_t top;
    int32_t width;
    int32_t height;
    // Rows of numbers of `colours`, `pitch` bytes apart.
    const uint8_t *pixels;
    int32_t pitch;
    // 256 of them, as 0xAARRGGBB.
    const uint32_t *colours;
} FeatherSubtitlePicture;

typedef struct {
    double start;
    char title[256];
} FeatherChapter;

// How much the picture decoder leaves out to keep up.
enum {
    FEATHER_SKIP_NOTHING = 0,
    // The pictures that no other one needs.
    FEATHER_SKIP_SOME = 1,
    // All but the key pictures.
    FEATHER_SKIP_MOST = 2,
};

// Something that is read by the caller's own functions, such as a file on a web server.
typedef struct {
    const void *source;
    // Fills the start of `data`, and waits for some. Returns the number of bytes, 0 at the end, or -1.
    int32_t (*read)(const void *source, uint8_t *data, int32_t size);
    // The next read begins at this byte.
    void (*jump)(const void *source, int64_t to);
    // The number of bytes, or -1.
    int64_t size;
    // It can jump to any place, and not only to its start.
    int32_t jumps;
} FeatherReader;

// Opens the one file at `path`, or with `path` NULL what the `count` readers read: one, or two when the
// sound of the first is a file of its own. Nothing in a file can make another one be opened.
FeatherMedia *feather_open(const char *path, const FeatherReader *readers, int32_t count, FeatherCheck check,
                     const void *opaque, FeatherInfo *info, char *error, int32_t error_size);
void feather_close(FeatherMedia *media);

// Describes stream `index`. Those of a separate sound file come last. Returns 0 past the last stream,
// and 1 otherwise, with `kind` 0 for a stream that is neither sound nor subtitles.
int32_t feather_stream(const FeatherMedia *media, int32_t index, FeatherStream *stream);
// The stream that the sound comes from, or a negative number.
int32_t feather_sound_stream(const FeatherMedia *media);
// Takes the sound from another stream. After feather_open_audio, seek before the next sound.
// Returns 1, or 0 when that stream cannot be decoded: then nothing changes.
int32_t feather_select_sound(FeatherMedia *media, int32_t stream);
// Keeps the text subtitles of all streams as the file is read, for feather_next_subtitle.
void feather_read_subtitles(FeatherMedia *media);
// Reads the file up to `until` seconds before its packets are asked for, within the limits of the
// queues. A call reads a few packets, and returns 1 when there is more to read.
int32_t feather_read_ahead(FeatherMedia *media, double until);
// Also reads one stream of picture subtitles, or none for a negative `stream`. They come from the next
// packets on, so seek to see what shows now. Returns 1, or 0 when that stream cannot be decoded.
int32_t feather_select_pictures(FeatherMedia *media, int32_t stream);
// Returns 1 with the next subtitle that was read, or 0.
int32_t feather_next_subtitle(FeatherMedia *media, FeatherSubtitle *subtitle);
// Returns 1 with picture `index` of that subtitle, or 0 when it cannot be shown.
int32_t feather_subtitle_picture(const FeatherMedia *media, int32_t index, FeatherSubtitlePicture *picture);

// Returns 1 with chapter `index`, or 0 past the last one.
int32_t feather_chapter(const FeatherMedia *media, int32_t index, FeatherChapter *chapter);

// Each of the two opens its decoder once. A second call fails.
// Returns 1 when the graphics card decodes, 0 when the processor does, and a negative number on failure.
// `d3d11_device` is an ID3D11Device; it must be safe to use from more than one thread.
int32_t feather_open_video(FeatherMedia *media, void *d3d11_device);
// Returns 0, or a negative number on failure.
int32_t feather_open_audio(FeatherMedia *media, int32_t rate, int32_t channels, uint32_t channel_mask);

int32_t feather_next_picture(FeatherMedia *media, FeatherPicture *picture);
void feather_picture_free(void *frame);
int32_t feather_next_sound(FeatherMedia *media, FeatherSound *sound);

// Copies the tag of that name, such as "title", or an empty string.
void feather_tag(const FeatherMedia *media, const char *name, char *text, int32_t size);

// Writes the middle square of the cover into `pixels`, `size` rows of `size` BGRA pixels, and frees
// the cover that the file holds. Returns 1, or 0 without a cover that can be shown.
int32_t feather_cover(FeatherMedia *media, int32_t size, uint8_t *pixels);

// Stretches the sound that follows the next seek to play that much faster, at the same pitch. The
// times of the sound stay times in the file.
void feather_set_speed(FeatherMedia *media, double speed);

// How much the picture decoder leaves out from now on. A seek takes it back to nothing.
void feather_set_skip(FeatherMedia *media, int32_t skip);

// Seconds, or negative when that is not known. A jump of the timestamps changes it.
double feather_duration(const FeatherMedia *media);

// Goes to the last key picture at or before `seconds`.
int32_t feather_seek(FeatherMedia *media, double seconds);

// Playback goes on at `seconds` after a seek that went to the start. The pictures before are not shown.
void feather_aim(FeatherMedia *media, double seconds);

// The number of broken packets and pictures seen so far.
int32_t feather_damage(const FeatherMedia *media);
