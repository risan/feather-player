// Opens a media file with FFmpeg and hands out pictures and sound.
// FFmpeg's structs stay behind this header. `src/media.rs` mirrors these types.
// One WrenMedia belongs to one thread.
#pragma once

#include <stdint.h>

typedef struct WrenMedia WrenMedia;

enum {
    WREN_OK = 0,
    // The stream has no more data.
    WREN_END = 1,
    // The queue of the other stream is full: that stream must be read first.
    WREN_BLOCKED = 2,
    // The stream cannot be decoded any further. Its packets are dropped from now on.
    WREN_FAILED = 3,
    // The caller's check asked to stop. Nothing is lost.
    WREN_INTERRUPTED = 4,
};

// What a WrenCheck answers. It is asked while the calls below work.
enum {
    // The file is being closed: stop everything.
    WREN_QUIT = 1,
    // A seek is waiting: stop decoding for the old position.
    WREN_SEEK = 2,
};

typedef int32_t (*WrenCheck)(const void *opaque);

// What wren_seek did.
enum {
    WREN_MOVED = 0,
    // The file cannot go there. It is open again at its start.
    WREN_AT_START = 1,
    // Nothing more can be read.
    WREN_LOST = -1,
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
    // Of the sound. `bits` is 0 for a codec that loses information. `codec` is a static string.
    const char *codec;
    int32_t sample_rate;
    int32_t bits;
} WrenInfo;

typedef struct {
    // Release with wren_picture_free. It keeps `texture` or `pixels` alive.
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
    double time;
    // Seconds that this picture lasts.
    double duration;
} WrenPicture;

typedef struct {
    // Interleaved, valid until the next call.
    const float *samples;
    // The number of floats: frames times channels.
    int32_t count;
    double time;
} WrenSound;

// Opens the one file at `path`. Nothing in that file can make another one be opened.
WrenMedia *wren_open(const char *path, WrenCheck check, const void *opaque, WrenInfo *info, char *error,
                     int32_t error_size);
void wren_close(WrenMedia *media);

// Each of the two opens its decoder once. A second call fails.
// Returns 1 when the graphics card decodes, 0 when the processor does, and a negative number on failure.
// `d3d11_device` is an ID3D11Device; it must be safe to use from more than one thread.
int32_t wren_open_video(WrenMedia *media, void *d3d11_device);
// Returns 0, or a negative number on failure.
int32_t wren_open_audio(WrenMedia *media, int32_t rate, int32_t channels, uint32_t channel_mask);

int32_t wren_next_picture(WrenMedia *media, WrenPicture *picture);
void wren_picture_free(void *frame);
int32_t wren_next_sound(WrenMedia *media, WrenSound *sound);

// Copies the tag of that name, such as "title", or an empty string.
void wren_tag(const WrenMedia *media, const char *name, char *text, int32_t size);

// Writes the middle square of the cover into `pixels`, `size` rows of `size` BGRA pixels, and frees
// the cover that the file holds. Returns 1, or 0 without a cover that can be shown.
int32_t wren_cover(WrenMedia *media, int32_t size, uint8_t *pixels);

// Stretches the sound that follows the next seek to play that much faster, at the same pitch. The
// times of the sound stay times in the file.
void wren_set_speed(WrenMedia *media, double speed);

// Goes to the last key picture at or before `seconds`.
int32_t wren_seek(WrenMedia *media, double seconds);

// The number of broken packets and pictures seen so far.
int32_t wren_damage(const WrenMedia *media);
