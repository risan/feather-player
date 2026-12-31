#define COBJMACROS
#include <d3d11.h>
#include <float.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavfilter/avfilter.h>
#include <libavfilter/buffersink.h>
#include <libavfilter/buffersrc.h>
#include <libavformat/avformat.h>
#include <libavutil/avstring.h>
#include <libavutil/avutil.h>
#include <libavutil/channel_layout.h>
#include <libavutil/cpu.h>
#include <libavutil/display.h>
#include <libavutil/fifo.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_d3d11va.h>
#include <libavutil/imgutils.h>
#include <libavutil/opt.h>
#include <libavutil/pixdesc.h>
#include <libavutil/time.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>

#include "media.h"

#define VIDEO 0
#define AUDIO 1

// A file with badly interleaved streams must not fill the memory.
static const size_t QUEUE_LIMIT[2] = {64 * 1024 * 1024, 8 * 1024 * 1024};

// Tiny packets cost far more than their bytes, so their number has a limit too.
#define QUEUE_PACKETS 10000

// Surfaces that the player holds: its picture queue, the shown picture and the one being passed on.
#define HELD_PICTURES 6

#define SOFTWARE_THREADS 4

// A decoder that only ever fails must not keep the thread busy for ever.
#define DECODE_FAILURES 500
#define READ_RETRIES 1000

// A cover comes from the file: these bound what decoding it can take. Still pictures only, decoded
// in this process.
#define COVER_BYTES (16 * 1024 * 1024)
#define COVER_PIXELS (6000 * 6000)
#define COVER_CODECS "mjpeg,png,bmp,gif,webp,tiff"

// Tracks of one kind that are offered, subtitles that wait to be taken, and the size of one.
#define TRACKS 64
#define SUBTITLES 1000
#define SUBTITLE_BYTES (64 * 1024)
// One that is a picture, and the pixels of the screen that it is for.
#define PICTURE_BYTES (2 * 1024 * 1024)
#define PICTURE_PIXELS (4096 * 2304)
// The memory that the subtitles which wait can keep alive.
#define SUBTITLE_QUEUE (4 * 1024 * 1024)

// Jumps forward that are remembered, so that a seek can pass them.
#define JOINS 256
// Packets that one call reads ahead, so that the caller stays busy with what it decodes.
#define READ_AHEAD 64

// A jump of the timestamps by more seconds than this is taken out.
#define JUMP 10.0

#define READER_BUFFER (32 * 1024)

// The containers of video and music. A format that can name other files or addresses, such as a
// playlist or a session description, must not be in this list.
#define FORMATS                                                                                        \
    "matroska,mov,avi,mpegts,mpeg,mpegvideo,asf,flv,live_flv,ogg,wav,w64,aiff,flac,mp3,aac,loas,ac3," \
    "eac3,dts,dtshd,truehd,mlp,amr,ape,wv,tta,tak,mpc,mpc8,au,caf,rm,h264,hevc,av1,obu,ivf,m4v,vc1," \
    "gif,nut,mxf,gxf,dsf,wtv,dv,swf"

// Where a stream's timestamps are, to see when they jump.
typedef struct {
    int seen;
    // The raw time that the next packet should have.
    double next;
    // What is added to the raw times, so that time goes on across a jump.
    double offset;
} Times;

// A jump forward: the raw time of the first packet after it, and the seconds that it left out.
typedef struct {
    double at;
    double gap;
} Join;

struct FeatherMedia {
    char *url;
    FeatherReader readers[2];
    int reader_count;
    FeatherCheck check;
    const void *opaque;
    // The file, and the one that its sound is in when that is separate.
    AVIOContext *file[2];
    AVFormatContext *format;
    AVFormatContext *sound;
    // -1 when the file has no such stream or it cannot be decoded.
    int stream[2];
    // feather_open_video or feather_open_audio was called.
    int opened[2];
    // The stream gave at least one picture or some sound.
    int produced[2];
    AVCodecContext *decoder[2];
    AVFifo *queue[2];
    size_t queued[2];
    // A small copy of a picture, to wait for the card.
    ID3D11Texture2D *corner;
    DXGI_FORMAT corner_format;
    // Where the last seek goes, and what the caller lets the picture decoder leave out.
    double target;
    // The time of the latest picture up to that place that the decoder was given.
    double covered;
    enum AVDiscard skip;
    // The last packet given to the picture decoder, for the change from the card to the processor.
    AVPacket *sent;
    // Of the file that each stream is in.
    int at_end[2];
    // No output since the last seek: errors are expected then, not damage.
    int fresh[2];
    int damage;
    double start;
    double next_time[2];
    double frame_duration;
    AVFrame *frame[2];
    // The picture that the hardware probe decoded, still to be handed out.
    int has_probed;
    SwrContext *resampler;
    AVChannelLayout out_layout;
    int out_rate;
    int in_rate;
    int in_format;
    AVChannelLayout in_layout;
    float *samples;
    int samples_capacity;
    // The time of the next sample that the resampler gives.
    double sound_time;
    // frame[AUDIO] waits until the last samples of the old format are handed out.
    int pending_sound;
    // Time stretching, set up only at other speeds than 1.
    double speed;
    AVFilterGraph *tempo;
    AVFilterContext *tempo_source;
    AVFilterContext *tempo_sink;
    // Sound on its way into the filter or out of it.
    AVFrame *tempo_frame;
    // The time of the first sample that went in, and the samples that went in and came out.
    double tempo_start;
    int64_t tempo_in;
    int64_t tempo_out;
    int tempo_ended;
    // Sound after a jump of the timestamps, which waits until the old filter is empty.
    FeatherSound held;
    int has_held;
    SwsContext *converter;
    AVBufferPool *pool;
    size_t pool_size;
    // Text subtitle streams are read, and their packets wait in `subtitles`.
    int reads_subtitles;
    AVFifo *subtitles;
    AVPacket *subtitle;
    // The stream of picture subtitles that is read too, or -1, and what its latest packet shows.
    int picture_stream;
    AVCodecContext *picture_decoder;
    AVSubtitle pictures;
    int rotation;
    Times times[2];
    // The jumps forward that were read, in the order of their raw times.
    Join joins[JOINS];
    int join_count;
    // Seconds of timestamps that they leave out, at most.
    double skipped;
    // The bytes that the waiting subtitles keep alive.
    size_t subtitle_bytes;
    // The latest time of the sound and picture that were read.
    double read_to;
    // A jump back leaves the length unknown.
    int no_length;
};

// The file that the stream of this kind is in.
static AVFormatContext *file_of(const FeatherMedia *m, int kind) {
    return kind == AUDIO && m->sound ? m->sound : m->format;
}

static int stopped(const FeatherMedia *m, int reasons) {
    return m->check(m->opaque) & reasons;
}

static int interrupted(void *media) {
    return stopped(media, FEATHER_QUIT);
}

// Refuses what a demuxer wants to open besides the file itself.
static int deny_open(AVFormatContext *format, AVIOContext **file, const char *url, int flags, AVDictionary **options) {
    (void)format, (void)file, (void)url, (void)flags, (void)options;

    return AVERROR(EPERM);
}

static void free_packets(AVFifo *queue) {
    AVPacket *packet;

    while (av_fifo_read(queue, &packet, 1) >= 0) {
        av_packet_free(&packet);
    }
}

// The caller's reader failed, which says nothing about what is in the file.
static int is_lost(const FeatherMedia *m) {
    return m->reader_count && ((m->file[0] && m->file[0]->error) || (m->file[1] && m->file[1]->error));
}

static void clear_queue(FeatherMedia *m, int kind) {
    free_packets(m->queue[kind]);
    m->queued[kind] = 0;
}

// The memory that a queued packet keeps alive, which can be far more than its payload.
static size_t packet_cost(const AVPacket *packet) {
    size_t cost = sizeof(*packet) + (packet->buf ? packet->buf->size : (size_t)packet->size);

    for (int i = 0; i < packet->side_data_elems; i++) {
        cost += packet->side_data[i].size;
    }

    return cost;
}

static void clear_subtitles(FeatherMedia *m) {
    free_packets(m->subtitles);
    av_packet_free(&m->subtitle);
    avsubtitle_free(&m->pictures);
    m->subtitle_bytes = 0;
}

static void drop_tempo(FeatherMedia *m) {
    avfilter_graph_free(&m->tempo);
    m->tempo_ended = 0;
    m->has_held = 0;
}

static void close_input(FeatherMedia *m) {
    avformat_close_input(&m->format);
    avformat_close_input(&m->sound);

    for (int i = 0; i < 2; i++) {
        if (m->file[i] && m->reader_count) {
            av_freep(&m->file[i]->buffer);
            avio_context_free(&m->file[i]);
        } else {
            avio_closep(&m->file[i]);
        }
    }
}

static int read_reader(void *opaque, uint8_t *data, int size) {
    const FeatherReader *reader = opaque;
    int32_t read = reader->read(reader->source, data, size);

    return read > 0 ? read : read == 0 ? AVERROR_EOF : AVERROR(EIO);
}

static int64_t seek_reader(void *opaque, int64_t offset, int whence) {
    const FeatherReader *reader = opaque;

    if (whence == AVSEEK_SIZE) {
        return reader->size >= 0 ? reader->size : AVERROR(ENOSYS);
    }

    // FFmpeg turns every other kind of seek into this one.
    if (whence != SEEK_SET || offset < 0) {
        return AVERROR(EINVAL);
    }

    reader->jump(reader->source, offset);

    return offset;
}

static AVIOContext *open_reader(FeatherReader *reader) {
    uint8_t *buffer = av_malloc(READER_BUFFER);

    if (!buffer) {
        return NULL;
    }

    reader->jump(reader->source, 0);
    AVIOContext *file =
        avio_alloc_context(buffer, READER_BUFFER, 0, reader, read_reader, NULL, reader->jumps ? seek_reader : NULL);

    if (!file) {
        av_free(buffer);
    }

    return file;
}

// Reads what the streams hold. An attached picture comes from the file and must not be decoded here:
// no picture fits into one pixel, and draw_cover decodes it within its own limits.
static int find_streams(AVFormatContext *format) {
    unsigned count = format->nb_streams;
    AVDictionary **options = av_calloc(count, sizeof(*options));

    if (!options) {
        return AVERROR(ENOMEM);
    }

    int result = 0;

    for (unsigned i = 0; result >= 0 && i < count; i++) {
        if (format->streams[i]->disposition & AV_DISPOSITION_ATTACHED_PIC) {
            result = av_dict_set(&options[i], "max_pixels", "1", 0);

            if (result >= 0) {
                result = av_dict_set(&options[i], "codec_whitelist", COVER_CODECS, 0);
            }
        }
    }

    if (result >= 0) {
        result = avformat_find_stream_info(format, options);
    }

    for (unsigned i = 0; i < count; i++) {
        av_dict_free(&options[i]);
    }

    av_free(options);

    return result;
}

// Opens m->url or the reader of that index, and nothing else, whatever the file says.
static int open_file(FeatherMedia *m, int index, AVFormatContext **format) {
    const AVIOInterruptCB interrupt = {interrupted, m};
    AVIOContext **file = &m->file[index];
    int result = 0;

    // The player opens the file itself and hands it to the demuxer. Three rules then keep a demuxer
    // from opening anything more: only containers may read it, no protocol is allowed (nested
    // demuxers inherit this list), and the demuxer's own open call fails.
    if (m->reader_count) {
        *file = open_reader(&m->readers[index]);
        result = *file ? 0 : AVERROR(ENOMEM);
    } else {
        AVDictionary *options = NULL;
        result = av_dict_set(&options, "protocol_whitelist", "file", 0);

        if (result >= 0) {
            result = avio_open2(file, m->url, AVIO_FLAG_READ, &interrupt, &options);
        }

        av_dict_free(&options);
    }

    if (result < 0) {
        return result;
    }

    *format = avformat_alloc_context();

    if (!*format) {
        return AVERROR(ENOMEM);
    }

    (*format)->pb = *file;
    (*format)->interrupt_callback = interrupt;
    (*format)->io_open = deny_open;
    (*format)->protocol_whitelist = av_strdup("none");
    (*format)->format_whitelist = av_strdup(FORMATS);

    if (!(*format)->protocol_whitelist || !(*format)->format_whitelist) {
        return AVERROR(ENOMEM);
    }

    // Frees the context when it fails.
    result = avformat_open_input(format, m->url, NULL, NULL);

    if (result < 0) {
        return result;
    }

    return find_streams(*format);
}

// An attached picture can be many megabytes, and nothing reads it after feather_cover. The header says
// that only libavformat changes it, and offers no way to drop it. Unref is safe: in libavformat 9.1
// only the freeing of the stream and the queue after a seek read it, both accept an empty packet, and
// that queue skips a discarded stream.
static void drop_covers(AVFormatContext *format) {
    for (unsigned i = 0; format && i < format->nb_streams; i++) {
        if (format->streams[i]->disposition & AV_DISPOSITION_ATTACHED_PIC) {
            av_packet_unref(&format->streams[i]->attached_pic);
        }
    }
}

static int open_input(FeatherMedia *m) {
    int result = open_file(m, 0, &m->format);

    if (result >= 0 && m->reader_count == 2) {
        result = open_file(m, 1, &m->sound);
        // Beside a picture, no cover is shown.
        drop_covers(m->sound);
    }

    return result;
}

static int is_text(enum AVCodecID id) {
    return id == AV_CODEC_ID_SUBRIP || id == AV_CODEC_ID_ASS || id == AV_CODEC_ID_SSA || id == AV_CODEC_ID_WEBVTT ||
           id == AV_CODEC_ID_MOV_TEXT || id == AV_CODEC_ID_TEXT;
}

// Whether the packets of this stream are subtitles that are kept.
static int is_read_subtitle(const FeatherMedia *m, int index) {
    const AVCodecParameters *stream = m->format->streams[index]->codecpar;

    return index == m->picture_stream || (m->reads_subtitles && index < TRACKS &&
                                          stream->codec_type == AVMEDIA_TYPE_SUBTITLE && is_text(stream->codec_id));
}

static void discard_other_streams(FeatherMedia *m) {
    for (unsigned i = 0; i < m->format->nb_streams; i++) {
        int sound = !m->sound && (int)i == m->stream[AUDIO];
        int used = (int)i == m->stream[VIDEO] || sound || is_read_subtitle(m, i);
        m->format->streams[i]->discard = used ? AVDISCARD_DEFAULT : AVDISCARD_ALL;
    }

    for (unsigned i = 0; m->sound && i < m->sound->nb_streams; i++) {
        m->sound->streams[i]->discard = (int)i == m->stream[AUDIO] ? AVDISCARD_DEFAULT : AVDISCARD_ALL;
    }
}

// Opens the file again, for one that cannot go back to its start.
static int reopen(FeatherMedia *m) {
    close_input(m);

    if (open_input(m) < 0) {
        close_input(m);

        return 0;
    }

    for (int kind = 0; kind < 2; kind++) {
        if (m->stream[kind] >= (int)file_of(m, kind)->nb_streams) {
            close_input(m);

            return 0;
        }
    }

    discard_other_streams(m);
    drop_covers(m->format);

    return 1;
}

void feather_close(FeatherMedia *m) {
    if (!m) {
        return;
    }

    for (int kind = 0; kind < 2; kind++) {
        if (m->queue[kind]) {
            clear_queue(m, kind);
            av_fifo_freep2(&m->queue[kind]);
        }

        avcodec_free_context(&m->decoder[kind]);
        av_frame_free(&m->frame[kind]);
    }

    av_packet_free(&m->sent);

    if (m->corner) {
        ID3D11Texture2D_Release(m->corner);
    }

    if (m->subtitles) {
        clear_subtitles(m);
        av_fifo_freep2(&m->subtitles);
    }

    avcodec_free_context(&m->picture_decoder);
    swr_free(&m->resampler);
    av_channel_layout_uninit(&m->out_layout);
    av_channel_layout_uninit(&m->in_layout);
    av_freep(&m->samples);
    drop_tempo(m);
    av_frame_free(&m->tempo_frame);
    sws_free_context(&m->converter);
    av_buffer_pool_uninit(&m->pool);
    close_input(m);
    av_free(m->url);
    av_free(m);
}

static FeatherMedia *fail(FeatherMedia *m, char *error, int size, const char *what) {
    av_strlcpy(error, what, size);
    feather_close(m);

    return NULL;
}

// The degrees to turn a picture clockwise, from the matrix that says how it is to be shown.
static int rotation_of(const int32_t *matrix, size_t size) {
    if (size < 9 * sizeof(*matrix)) {
        return 0;
    }

    double turned = av_display_rotation_get(matrix);

    // To the nearest quarter. The matrix counts the other way round.
    return isfinite(turned) ? ((int)lround(-turned / 90) % 4 + 4) % 4 * 90 : 0;
}

// Why a file does not open, for the user.
static const char *reason(int code) {
    switch (code) {
    case AVERROR(ENOENT):
        return "Feather Player cannot find this file. It may have been moved or deleted";
    case AVERROR(EACCES):
        return "Feather Player may not open this file. You may lack permission, or another program uses it";
    case AVERROR_INVALIDDATA:
        return "This file is damaged, or it is not a video or music file";
    // What the demuxer answers to a container that is not in FORMATS.
    case AVERROR(EINVAL):
    case AVERROR_DEMUXER_NOT_FOUND:
        return "Feather Player does not play this kind of file";
    case AVERROR(ENOMEM):
        return "Not enough memory";
    default:
        return "Feather Player cannot read this file";
    }
}

// The bits of a sample, for sound that keeps all of it. 0 otherwise.
static int bits_of(const AVCodecParameters *sound) {
    const AVCodecDescriptor *codec = avcodec_descriptor_get(sound->codec_id);

    if (!codec || !(codec->props & AV_CODEC_PROP_LOSSLESS) || (codec->props & AV_CODEC_PROP_LOSSY)) {
        return 0;
    }

    return sound->bits_per_raw_sample ? sound->bits_per_raw_sample : sound->bits_per_coded_sample;
}

static int find_video(const AVFormatContext *format) {
    int found = -1;

    for (unsigned i = 0; i < format->nb_streams; i++) {
        const AVStream *stream = format->streams[i];

        // Cover art is a video stream too, and music must stay music.
        if (stream->codecpar->codec_type != AVMEDIA_TYPE_VIDEO || (stream->disposition & AV_DISPOSITION_ATTACHED_PIC)) {
            continue;
        }

        if (found < 0 || (stream->disposition & AV_DISPOSITION_DEFAULT)) {
            found = i;

            if (stream->disposition & AV_DISPOSITION_DEFAULT) {
                break;
            }
        }
    }

    return found;
}

static double start_of(const AVFormatContext *format) {
    return format->start_time == AV_NOPTS_VALUE ? 0 : (double)format->start_time / AV_TIME_BASE;
}

// What feather_open says about the file. Also takes from its picture stream what every picture needs.
static void describe_file(FeatherMedia *m, FeatherInfo *info) {
    // Two files of one film count from the same moment, also when one of them begins later.
    m->start = m->sound ? FFMIN(start_of(m->format), start_of(m->sound)) : start_of(m->format);
    m->frame_duration = 1.0 / 25;
    m->covered = -DBL_MAX;
    memset(info, 0, sizeof(*info));
    info->duration = feather_duration(m);
    info->has_video = m->stream[VIDEO] >= 0;
    info->has_audio = m->stream[AUDIO] >= 0;

    if (info->has_video) {
        AVStream *stream = m->format->streams[m->stream[VIDEO]];
        AVRational rate = av_guess_frame_rate(m->format, stream, NULL);

        if (rate.num > 0 && rate.den > 0 && av_q2d(rate) <= 1000) {
            m->frame_duration = 1.0 / av_q2d(rate);
        }

        AVRational aspect = av_guess_sample_aspect_ratio(m->format, stream, NULL);
        double shape = aspect.num > 0 && aspect.den > 0 ? av_q2d(aspect) : 1;
        info->width = (int32_t)llround(FFMIN(stream->codecpar->width * shape, 32768));
        info->height = stream->codecpar->height;

        const AVPacketSideData *matrix = av_packet_side_data_get(
            stream->codecpar->coded_side_data, stream->codecpar->nb_coded_side_data, AV_PKT_DATA_DISPLAYMATRIX);
        m->rotation = matrix ? rotation_of((const int32_t *)matrix->data, matrix->size) : 0;

        if (m->rotation % 180) {
            int32_t width = info->width;
            info->width = info->height;
            info->height = width;
        }
    }

    info->frame_duration = m->frame_duration;
}

FeatherMedia *feather_open(const char *path, const FeatherReader *readers, int32_t count, FeatherCheck check,
                     const void *opaque, FeatherInfo *info, char *error, int32_t error_size) {
    av_log_set_level(AV_LOG_ERROR);

    FeatherMedia *m = av_mallocz(sizeof(*m));

    if (!m) {
        return fail(NULL, error, error_size, "Not enough memory");
    }

    m->check = check;
    m->opaque = opaque;
    m->speed = 1;
    m->picture_stream = -1;

    for (int kind = 0; kind < 2; kind++) {
        m->stream[kind] = -1;
        m->queue[kind] = av_fifo_alloc2(64, sizeof(AVPacket *), AV_FIFO_FLAG_AUTO_GROW);
        m->frame[kind] = av_frame_alloc();
    }

    m->subtitles = av_fifo_alloc2(8, sizeof(AVPacket *), AV_FIFO_FLAG_AUTO_GROW);
    // The name of a file tells some formats apart. An address must not.
    m->url = path ? av_asprintf("file:%s", path) : av_strdup("");

    for (int i = 0; !path && i < FFMIN(count, 2); i++) {
        m->readers[i] = readers[i];
        m->reader_count++;
    }

    if (!m->queue[VIDEO] || !m->queue[AUDIO] || !m->frame[VIDEO] || !m->frame[AUDIO] || !m->subtitles || !m->url) {
        return fail(m, error, error_size, "Not enough memory");
    }

    int result = open_input(m);

    if (result < 0 || stopped(m, FEATHER_QUIT)) {
        return fail(m, error, error_size, reason(result));
    }

    m->stream[VIDEO] = find_video(m->format);
    m->stream[AUDIO] = av_find_best_stream(file_of(m, AUDIO), AVMEDIA_TYPE_AUDIO, -1,
                                           m->sound ? -1 : m->stream[VIDEO], NULL, 0);

    if (m->stream[AUDIO] < 0) {
        m->stream[AUDIO] = -1;
    }

    if (m->stream[VIDEO] < 0 && m->stream[AUDIO] < 0) {
        return fail(m, error, error_size, "The file has no picture and no sound");
    }

    discard_other_streams(m);
    describe_file(m, info);

    return m;
}

static void copy_metadata(const AVDictionary *metadata, const char *name, char *text, size_t size) {
    const AVDictionaryEntry *entry = av_dict_get(metadata, name, NULL, 0);
    av_strlcpy(text, entry ? entry->value : "", size);
}

void feather_tag(const FeatherMedia *m, const char *name, char *text, int32_t size) {
    copy_metadata(m->format ? m->format->metadata : NULL, name, text, size);

    // Ogg files keep their tags with the sound stream.
    if (!text[0] && m->format && m->stream[AUDIO] >= 0) {
        copy_metadata(file_of(m, AUDIO)->streams[m->stream[AUDIO]]->metadata, name, text, size);
    }
}

int32_t feather_stream(const FeatherMedia *m, int32_t index, FeatherStream *out) {
    memset(out, 0, sizeof(*out));
    out->codec = "";

    if (!m->format || index < 0) {
        return 0;
    }

    const AVFormatContext *format = m->format;

    if (m->sound && index >= (int)format->nb_streams) {
        index -= (int)format->nb_streams;
        format = m->sound;
    }

    if (index >= (int)FFMIN(format->nb_streams, TRACKS)) {
        return 0;
    }

    const AVStream *stream = format->streams[index];
    const AVCodecParameters *codec = stream->codecpar;
    out->kind = codec->codec_type == AVMEDIA_TYPE_AUDIO      ? FEATHER_SOUND
                : codec->codec_type == AVMEDIA_TYPE_SUBTITLE ? FEATHER_SUBTITLE
                                                             : 0;

    // Of two files, the first is there for its picture and subtitles, and the other for one sound.
    if (m->sound && (format == m->sound ? index != m->stream[AUDIO] : out->kind == FEATHER_SOUND)) {
        out->kind = 0;
    }

    out->text = is_text(codec->codec_id);
    out->forced = (stream->disposition & AV_DISPOSITION_FORCED) != 0;
    out->is_default = (stream->disposition & AV_DISPOSITION_DEFAULT) != 0;
    out->codec = avcodec_get_name(codec->codec_id);

    if (out->kind == FEATHER_SOUND) {
        out->channels = codec->ch_layout.nb_channels;
        out->sample_rate = codec->sample_rate;
        out->bits = bits_of(codec);
    }

    copy_metadata(stream->metadata, "language", out->language, sizeof(out->language));
    copy_metadata(stream->metadata, "title", out->title, sizeof(out->title));

    // MP4 keeps the name of a track here.
    if (!out->title[0]) {
        copy_metadata(stream->metadata, "name", out->title, sizeof(out->title));
    }

    return 1;
}

int32_t feather_sound_stream(const FeatherMedia *m) {
    return m->sound && m->stream[AUDIO] >= 0 ? (int32_t)m->format->nb_streams + m->stream[AUDIO] : m->stream[AUDIO];
}

void feather_read_subtitles(FeatherMedia *m) {
    m->reads_subtitles = 1;

    if (m->format) {
        discard_other_streams(m);
    }
}

// Decodes the picture subtitle that was taken, and describes what it shows.
static void decode_pictures(FeatherMedia *m, FeatherSubtitle *out) {
    AVCodecContext *decoder = m->picture_decoder;
    AVSubtitle *pictures = &m->pictures;
    int complete = 0;
    out->size = 0;

    if (out->stream != m->picture_stream ||
        avcodec_decode_subtitle2(decoder, pictures, &complete, m->subtitle) < 0 || !complete) {
        return;
    }

    if (pictures->pts != AV_NOPTS_VALUE) {
        out->time = (double)pictures->pts / AV_TIME_BASE - m->start;
    }

    out->time += pictures->start_display_time / 1000.0;

    if (pictures->end_display_time != UINT32_MAX && pictures->end_display_time > pictures->start_display_time) {
        out->duration = (pictures->end_display_time - pictures->start_display_time) / 1000.0;
    } else if (decoder->codec_id == AV_CODEC_ID_HDMV_PGS_SUBTITLE) {
        // The next one ends it. What a container says instead is often wrong.
        out->duration = 0;
    }

    out->pictures = (int32_t)pictures->num_rects;
    out->width = decoder->width;
    out->height = decoder->height;

    if ((out->width <= 0 || out->height <= 0) && m->stream[VIDEO] >= 0) {
        const AVCodecParameters *video = m->format->streams[m->stream[VIDEO]]->codecpar;
        out->width = video->width;
        out->height = video->height;

        // Those of a DVD are for a whole television screen, also over a film of half that size.
        if (decoder->codec_id == AV_CODEC_ID_DVD_SUBTITLE && video->width <= 720) {
            out->width = 720;
            out->height = video->height == 240 || video->height == 480 ? 480 : 576;
        }
    }
}

int32_t feather_next_subtitle(FeatherMedia *m, FeatherSubtitle *out) {
    av_packet_free(&m->subtitle);
    avsubtitle_free(&m->pictures);
    memset(out, 0, sizeof(*out));
    out->pictures = -1;

    if (!m->format || av_fifo_read(m->subtitles, &m->subtitle, 1) < 0) {
        return 0;
    }

    m->subtitle_bytes -= packet_cost(m->subtitle);

    const AVStream *stream = m->format->streams[m->subtitle->stream_index];
    AVRational base = stream->time_base;
    out->stream = m->subtitle->stream_index;
    out->data = m->subtitle->data;
    out->size = m->subtitle->size;
    out->time = m->subtitle->pts * av_q2d(base) - m->start;
    out->duration = m->subtitle->duration > 0 ? m->subtitle->duration * av_q2d(base) : 0;

    if (!is_text(stream->codecpar->codec_id)) {
        decode_pictures(m, out);
    }

    return 1;
}

int32_t feather_subtitle_picture(const FeatherMedia *m, int32_t index, FeatherSubtitlePicture *out) {
    const AVSubtitleRect *rect = index >= 0 && index < (int)m->pictures.num_rects ? m->pictures.rects[index] : NULL;

    if (!rect || rect->type != SUBTITLE_BITMAP || !rect->data[0] || !rect->data[1] || rect->w <= 0 || rect->h <= 0 ||
        rect->linesize[0] < rect->w || (int64_t)rect->w * rect->h > PICTURE_PIXELS) {
        return 0;
    }

    out->left = rect->x;
    out->top = rect->y;
    out->width = rect->w;
    out->height = rect->h;
    out->pixels = rect->data[0];
    out->pitch = rect->linesize[0];
    out->colours = (const uint32_t *)rect->data[1];

    return 1;
}

double feather_duration(const FeatherMedia *m) {
    if (!m->format || m->format->duration == AV_NOPTS_VALUE || m->no_length) {
        return -1;
    }

    double duration = (double)m->format->duration / AV_TIME_BASE;

    if (m->sound && m->sound->duration != AV_NOPTS_VALUE) {
        double end = FFMAX(start_of(m->format) + duration,
                           start_of(m->sound) + (double)m->sound->duration / AV_TIME_BASE);
        duration = end - m->start;
    }

    duration -= m->skipped;

    return duration > 0 ? duration : -1;
}

// The middle square of a picture, as a picture of its own: the scaler must not be given pointers into
// the middle of a row. Its start moves left or up as far as the format needs.
static AVFrame *middle_square(const AVFrame *source) {
    const AVPixFmtDescriptor *format = av_pix_fmt_desc_get(source->format);
    AVFrame *square = av_frame_alloc();

    if (!format || !square) {
        av_frame_free(&square);

        return NULL;
    }

    int side = FFMIN(source->width, source->height);
    int across = format->flags & AV_PIX_FMT_FLAG_BITSTREAM ? 8 : 1 << format->log2_chroma_w;
    int left = (source->width - side) / 2 / across * across;
    int top = (source->height - side) / 2 >> format->log2_chroma_h << format->log2_chroma_h;
    square->format = source->format;
    square->width = side;
    square->height = side;

    if (av_frame_get_buffer(square, 0) < 0) {
        av_frame_free(&square);

        return NULL;
    }

    // data[1] of a picture with a palette is the palette, which has no rows to skip.
    const uint8_t *data[4] = {source->data[0], source->data[1], source->data[2], source->data[3]};

    for (int plane = 0; plane < av_pix_fmt_count_planes(source->format); plane++) {
        int down = plane == 1 || plane == 2 ? top >> format->log2_chroma_h : top;
        data[plane] += down * source->linesize[plane] + av_image_get_linesize(source->format, left, plane);
    }

    av_image_copy(square->data, square->linesize, data, source->linesize, source->format, side, side);

    return square;
}

static int draw_cover(const AVStream *stream, int size, uint8_t *pixels) {
    enum AVCodecID id = stream->codecpar->codec_id;

    if (av_match_name(avcodec_get_name(id), COVER_CODECS) <= 0 || stream->attached_pic.size <= 0 ||
        stream->attached_pic.size > COVER_BYTES) {
        return 0;
    }

    const AVCodec *codec = avcodec_find_decoder(id);
    AVCodecContext *decoder = codec ? avcodec_alloc_context3(codec) : NULL;
    AVFrame *frame = av_frame_alloc();
    SwsContext *scaler = NULL;
    int drawn = 0;

    if (decoder && frame) {
        decoder->max_pixels = COVER_PIXELS;
        decoder->thread_count = 1;

        if (avcodec_open2(decoder, codec, NULL) >= 0 && avcodec_send_packet(decoder, &stream->attached_pic) >= 0 &&
            avcodec_send_packet(decoder, NULL) >= 0 && avcodec_receive_frame(decoder, frame) >= 0) {
            AVFrame *square = frame->width == frame->height ? frame : middle_square(frame);

            if (square) {
                scaler = sws_getContext(square->width, square->height, square->format, size, size, AV_PIX_FMT_BGRA,
                                        SWS_AREA, NULL, NULL, NULL);
            }

            if (scaler) {
                uint8_t *const rows[4] = {pixels};
                const int pitch[4] = {size * 4};
                drawn = sws_scale(scaler, (const uint8_t *const *)square->data, square->linesize, 0, square->height,
                                  rows, pitch) > 0;
            }

            if (square != frame) {
                av_frame_free(&square);
            }
        }
    }

    sws_freeContext(scaler);
    av_frame_free(&frame);
    avcodec_free_context(&decoder);

    return drawn;
}

int32_t feather_cover(FeatherMedia *m, int32_t size, uint8_t *pixels) {
    int drawn = 0;

    if (!m->format) {
        return 0;
    }

    for (unsigned i = 0; !drawn && i < m->format->nb_streams; i++) {
        const AVStream *stream = m->format->streams[i];

        if (stream->disposition & AV_DISPOSITION_ATTACHED_PIC) {
            drawn = draw_cover(stream, size, pixels);
        }
    }

    drop_covers(m->format);

    return drawn;
}

// Seconds that the jumps before this raw time left out. A packet of one stream can come a little
// before the join that the other one noted.
static double gaps_before(const FeatherMedia *m, double raw) {
    double gaps = 0;

    for (int i = 0; i < m->join_count && m->joins[i].at - JUMP / 2 <= raw; i++) {
        gaps += m->joins[i].gap;
    }

    return gaps;
}

// The raw time of a moment of the time that goes on, as far as the joins are known.
static double raw_time(const FeatherMedia *m, double time) {
    double gaps = 0;

    for (int i = 0; i < m->join_count && time >= m->joins[i].at - gaps - m->joins[i].gap; i++) {
        gaps += m->joins[i].gap;
    }

    return time + gaps;
}

int32_t feather_chapter(const FeatherMedia *m, int32_t index, FeatherChapter *out) {
    memset(out, 0, sizeof(*out));

    if (!m->format || index < 0 || index >= (int)m->format->nb_chapters) {
        return 0;
    }

    const AVChapter *chapter = m->format->chapters[index];
    double raw = chapter->start * av_q2d(chapter->time_base);
    out->start = raw - gaps_before(m, raw) - m->start;
    copy_metadata(chapter->metadata, "title", out->title, sizeof(out->title));

    return 1;
}

static void note_join(FeatherMedia *m, double at, double gap) {
    // After a jump back the raw times no longer tell the place.
    if (m->no_length || m->join_count == JOINS) {
        return;
    }

    int i = 0;

    while (i < m->join_count && m->joins[i].at < at) {
        i++;
    }

    // Known already, from an earlier time through it.
    if ((i > 0 && at - m->joins[i - 1].at < JUMP / 2) || (i < m->join_count && m->joins[i].at - at < JUMP / 2)) {
        return;
    }

    memmove(&m->joins[i + 1], &m->joins[i], (size_t)(m->join_count - i) * sizeof(Join));
    m->joins[i].at = at;
    m->joins[i].gap = gap;
    m->join_count++;
}

// Takes jumps of the timestamps out, so that time goes on. Sound and picture jump together: the
// stream that shows the jump second follows the first, and so keeps its place to it.
static void continue_times(FeatherMedia *m, int kind, AVPacket *packet) {
    AVRational base = file_of(m, kind)->streams[packet->stream_index]->time_base;
    int64_t stamp = packet->dts != AV_NOPTS_VALUE ? packet->dts : packet->pts;

    if (stamp == AV_NOPTS_VALUE || base.num <= 0 || base.den <= 0) {
        return;
    }

    Times *own = &m->times[kind];
    const Times *other = &m->times[1 - kind];
    double raw = stamp * av_q2d(base);

    if (!own->seen) {
        // At the start, or after a seek, which can land anywhere between the joins.
        own->offset = -gaps_before(m, raw);
    } else {
        double expected = own->next + own->offset;

        if (other->seen && other->offset != own->offset && fabs(raw + other->offset - expected) <= JUMP) {
            own->offset = other->offset;
        } else if (fabs(raw - own->next) > JUMP &&
                   // A long gap in one stream alone, such as in a row of still pictures, is not a jump.
                   !(other->seen && other->offset == own->offset && fabs(raw - other->next) <= JUMP)) {
            double change = expected - raw - own->offset;
            own->offset += change;

            if (change < 0) {
                note_join(m, raw, -change);
                m->skipped = FFMAX(m->skipped, -own->offset);
            } else {
                m->no_length = 1;
                m->join_count = 0;
            }
        }
    }

    own->seen = 1;
    own->next = raw + (packet->duration > 0 ? packet->duration * av_q2d(base) : 0);
}

static void shift_times(const FeatherMedia *m, int kind, AVPacket *packet) {
    AVRational base = file_of(m, kind)->streams[packet->stream_index]->time_base;

    if (m->times[kind].offset == 0 || base.num <= 0 || base.den <= 0) {
        return;
    }

    int64_t shift = llround(m->times[kind].offset / av_q2d(base));

    if (packet->pts != AV_NOPTS_VALUE) {
        packet->pts += shift;
    }

    if (packet->dts != AV_NOPTS_VALUE) {
        packet->dts += shift;
    }
}

// Keeps a subtitle until it is asked for. They are small, and the oldest goes when nobody asks.
static void keep_subtitle(FeatherMedia *m, AVPacket *packet) {
    AVPacket *oldest = NULL;
    int limit = packet->stream_index == m->picture_stream ? PICTURE_BYTES : SUBTITLE_BYTES;

    if (packet->pts == AV_NOPTS_VALUE || packet->size > limit || packet_cost(packet) > SUBTITLE_QUEUE) {
        av_packet_free(&packet);

        return;
    }

    size_t cost = packet_cost(packet);

    while ((av_fifo_can_read(m->subtitles) >= SUBTITLES || m->subtitle_bytes + cost > SUBTITLE_QUEUE) &&
           av_fifo_read(m->subtitles, &oldest, 1) >= 0) {
        m->subtitle_bytes -= packet_cost(oldest);
        av_packet_free(&oldest);
    }

    if (av_fifo_write(m->subtitles, &packet, 1) < 0) {
        av_packet_free(&packet);

        return;
    }

    m->subtitle_bytes += cost;
}

// Reads one packet of the file that the stream of this kind is in, and keeps it for its stream. At the
// end, sets at_end.
static int read_packet(FeatherMedia *m, int kind, int reasons) {
    AVFormatContext *format = file_of(m, kind);
    int retries = 0;
    AVPacket *packet = NULL;

    for (;;) {
        packet = av_packet_alloc();
        int result = packet ? av_read_frame(format, packet) : AVERROR(ENOMEM);

        if (result >= 0) {
            break;
        }

        av_packet_free(&packet);

        // A read that was cut short says nothing about the file.
        if (stopped(m, reasons)) {
            return FEATHER_INTERRUPTED;
        }

        if (result == AVERROR(EAGAIN) && ++retries < READ_RETRIES) {
            av_usleep(1000);
            continue;
        }

        if (result != AVERROR_EOF) {
            m->damage++;
        }

        m->at_end[kind] = 1;

        if (!m->sound) {
            m->at_end[1 - kind] = 1;
        }

        return FEATHER_OK;
    }

    int target = -1;

    for (int i = 0; i < 2; i++) {
        if (file_of(m, i) == format && packet->stream_index == m->stream[i]) {
            target = i;
            break;
        }
    }

    if (target < 0) {
        if (format == m->format && is_read_subtitle(m, packet->stream_index)) {
            AVRational base = m->format->streams[packet->stream_index]->time_base;

            // Subtitles have no sense of jumps of their own: they go by the picture's, and until
            // that is read after a seek, by the joins.
            if (!m->times[VIDEO].seen && packet->pts != AV_NOPTS_VALUE) {
                m->times[VIDEO].offset = -gaps_before(m, packet->pts * av_q2d(base));
            }

            shift_times(m, VIDEO, packet);
            keep_subtitle(m, packet);
        } else {
            av_packet_free(&packet);
        }

        return FEATHER_OK;
    }

    continue_times(m, target, packet);
    shift_times(m, target, packet);

    if (packet->flags & AV_PKT_FLAG_CORRUPT) {
        m->damage++;
    }

    int64_t stamp = packet->pts != AV_NOPTS_VALUE ? packet->pts : packet->dts;

    if (stamp != AV_NOPTS_VALUE) {
        double time = stamp * av_q2d(format->streams[packet->stream_index]->time_base) - m->start;
        m->read_to = FFMAX(m->read_to, time);
    }

    size_t cost = packet_cost(packet);

    if (cost > QUEUE_LIMIT[target] || av_fifo_write(m->queue[target], &packet, 1) < 0) {
        m->damage++;
        av_packet_free(&packet);

        return FEATHER_OK;
    }

    m->queued[target] += cost;

    return FEATHER_OK;
}

// Gives the next packet of one stream. Reads the file until there is one, and keeps the packets of
// the other stream for later. `reasons` are the ones that stop it.
static int next_packet(FeatherMedia *m, int kind, int reasons, AVPacket **out) {
    for (;;) {
        if (stopped(m, reasons)) {
            return FEATHER_INTERRUPTED;
        }

        if (av_fifo_read(m->queue[kind], out, 1) >= 0) {
            m->queued[kind] -= packet_cost(*out);

            return FEATHER_OK;
        }

        if (m->at_end[kind] || !m->format) {
            return FEATHER_END;
        }

        if (m->queued[1 - kind] > QUEUE_LIMIT[1 - kind] || av_fifo_can_read(m->queue[1 - kind]) >= QUEUE_PACKETS) {
            return FEATHER_BLOCKED;
        }

        if (read_packet(m, kind, reasons) == FEATHER_INTERRUPTED) {
            return FEATHER_INTERRUPTED;
        }
    }
}

int32_t feather_read_ahead(FeatherMedia *m, double until) {
    const int reasons = FEATHER_QUIT | FEATHER_SEEK;

    for (int count = 0; count < READ_AHEAD; count++) {
        if (!m->format || m->at_end[VIDEO] || m->read_to >= until) {
            return 0;
        }

        // Half of each queue stays free, so that what is read ahead never blocks a stream.
        for (int kind = 0; kind < 2; kind++) {
            if (m->queued[kind] > QUEUE_LIMIT[kind] / 2 || av_fifo_can_read(m->queue[kind]) >= QUEUE_PACKETS / 2) {
                return 0;
            }
        }

        if (stopped(m, reasons) || read_packet(m, VIDEO, reasons) == FEATHER_INTERRUPTED) {
            return 0;
        }
    }

    return 1;
}

// Drops a stream for good, so that its packets do not hold up the other one.
static void give_up(FeatherMedia *m, int kind) {
    if (m->format && m->stream[kind] >= 0) {
        file_of(m, kind)->streams[m->stream[kind]]->discard = AVDISCARD_ALL;
    }

    m->stream[kind] = -1;
    clear_queue(m, kind);
    avcodec_free_context(&m->decoder[kind]);
    av_frame_unref(m->frame[kind]);
}

static AVCodecContext *open_decoder(const AVStream *stream, const AVCodec *codec, ID3D11Device *device, int threads);

static int software_threads(void) {
    int processors = av_cpu_count();

    return FFMIN(processors, SOFTWARE_THREADS);
}

// Replaces the decoder of the graphics card, which refused the picture or keeps failing, with one
// on the processor. That one starts with the packet that the card could not take.
static int use_processor(FeatherMedia *m) {
    if (!m->format) {
        return 0;
    }

    const AVStream *stream = m->format->streams[m->stream[VIDEO]];
    AVCodecContext *decoder =
        open_decoder(stream, avcodec_find_decoder(stream->codecpar->codec_id), NULL, software_threads());

    if (!decoder) {
        return 0;
    }

    avcodec_free_context(&m->decoder[VIDEO]);
    m->decoder[VIDEO] = decoder;

    if (m->sent) {
        avcodec_send_packet(decoder, m->sent);
    }

    // Pictures before the next key picture may refer to ones that only the card has.
    m->fresh[VIDEO] = 1;

    return 1;
}

static double frame_time(const FeatherMedia *m, int kind, const AVFrame *frame) {
    if (frame->best_effort_timestamp == AV_NOPTS_VALUE) {
        return m->next_time[kind];
    }

    return frame->best_effort_timestamp * av_q2d(file_of(m, kind)->streams[m->stream[kind]]->time_base) - m->start;
}

// Waits until the card has decoded this picture, by reading a corner of it.
static void wait_for_card(FeatherMedia *m, const AVFrame *frame) {
    AVD3D11VADeviceContext *card = ((AVHWDeviceContext *)m->decoder[VIDEO]->hw_device_ctx->data)->hwctx;
    ID3D11Texture2D *texture = (ID3D11Texture2D *)frame->data[0];
    const D3D11_BOX box = {0, 0, 0, 2, 2, 1};
    D3D11_MAPPED_SUBRESOURCE mapped;
    D3D11_TEXTURE2D_DESC description;
    ID3D11Texture2D_GetDesc(texture, &description);

    // The pictures of a stream can change from 8 to 10 bits.
    if (m->corner && m->corner_format != description.Format) {
        ID3D11Texture2D_Release(m->corner);
        m->corner = NULL;
    }

    if (!m->corner) {
        m->corner_format = description.Format;
        description.Width = 2;
        description.Height = 2;
        description.ArraySize = 1;
        description.Usage = D3D11_USAGE_STAGING;
        description.BindFlags = 0;
        description.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        description.MiscFlags = 0;

        if (FAILED(ID3D11Device_CreateTexture2D(card->device, &description, NULL, &m->corner))) {
            return;
        }
    }

    ID3D11Resource *corner = (ID3D11Resource *)m->corner;
    ID3D11DeviceContext_CopySubresourceRegion(card->device_context, corner, 0, 0, 0, 0, (ID3D11Resource *)texture,
                                              (UINT)(intptr_t)frame->data[1], &box);

    if (SUCCEEDED(ID3D11DeviceContext_Map(card->device_context, corner, 0, D3D11_MAP_READ, 0, &mapped))) {
        ID3D11DeviceContext_Unmap(card->device_context, corner, 0);
    }
}

// The driver keeps a buffer of its own for each picture that the card has not decoded yet. On the way to
// the place of a seek that was 65 MB, which it held on to for 6 seconds.
static void hold_back(FeatherMedia *m, const AVFrame *frame) {
    // Not in playback: 4K at twice the speed has no time to wait.
    if (frame->format == AV_PIX_FMT_D3D11 && frame_time(m, VIDEO, frame) < m->target) {
        wait_for_card(m, frame);
    }
}

static double picture_time(const FeatherMedia *m, const AVPacket *packet) {
    return packet->pts * av_q2d(m->format->streams[m->stream[VIDEO]]->time_base) - m->start;
}

// On the way to the place of a seek, leaves out the pictures that no other one needs. The last one up to
// that place is shown until the next one comes, so only a picture with a later one before that place is
// left out. Those that others need come first, so the decoder mostly has that later one already.
static void skip_to_target(FeatherMedia *m, const AVPacket *packet) {
    int covered = packet->pts != AV_NOPTS_VALUE && picture_time(m, packet) < m->covered;
    m->decoder[VIDEO]->skip_frame = covered ? FFMAX(m->skip, AVDISCARD_NONREF) : m->skip;
}

// The decoder took the packet, so its picture will come.
static void cover(FeatherMedia *m, const AVPacket *packet) {
    if (packet->pts == AV_NOPTS_VALUE || (packet->flags & (AV_PKT_FLAG_CORRUPT | AV_PKT_FLAG_DISCARD))) {
        return;
    }

    double time = picture_time(m, packet);

    if (time <= m->target) {
        m->covered = FFMAX(m->covered, time);
    }
}

static void count_damage(FeatherMedia *m, int kind) {
    m->damage += !m->fresh[kind];

    // The broken picture can be the one that others were left out for.
    if (kind == VIDEO) {
        m->covered = -DBL_MAX;
    }
}

static int decode(FeatherMedia *m, int kind, int reasons) {
    int failures = 0;

    for (;;) {
        if (stopped(m, reasons)) {
            return FEATHER_INTERRUPTED;
        }

        AVCodecContext *decoder = m->decoder[kind];

        if (decoder->opaque || failures > DECODE_FAILURES) {
            if (!decoder->hw_device_ctx || !use_processor(m)) {
                return FEATHER_FAILED;
            }

            failures = 0;
            continue;
        }

        int result = avcodec_receive_frame(decoder, m->frame[kind]);

        if (result >= 0) {
            if (m->frame[kind]->decode_error_flags || (m->frame[kind]->flags & AV_FRAME_FLAG_CORRUPT)) {
                m->damage += !m->fresh[kind];
            }

            m->fresh[kind] = 0;

            if (kind == VIDEO) {
                hold_back(m, m->frame[VIDEO]);
            }

            return FEATHER_OK;
        }

        if (result == AVERROR_EOF) {
            // A stream that never gave anything did not just end.
            return m->produced[kind] || is_lost(m) ? FEATHER_END : FEATHER_FAILED;
        }

        if (result != AVERROR(EAGAIN)) {
            count_damage(m, kind);
            failures++;
        }

        AVPacket *packet = NULL;
        int read = next_packet(m, kind, reasons, &packet);

        if (read == FEATHER_BLOCKED || read == FEATHER_INTERRUPTED) {
            return read;
        }

        if (read == FEATHER_END) {
            if (avcodec_send_packet(decoder, NULL) == AVERROR_EOF && result != AVERROR(EAGAIN)) {
                return m->produced[kind] || is_lost(m) ? FEATHER_END : FEATHER_FAILED;
            }

            continue;
        }

        if (kind == VIDEO) {
            skip_to_target(m, packet);
        }

        result = avcodec_send_packet(decoder, packet);

        if (result < 0 && result != AVERROR(EAGAIN)) {
            count_damage(m, kind);
            failures++;
        }

        if (kind == VIDEO) {
            if (result >= 0) {
                cover(m, packet);
            }

            av_packet_free(&m->sent);
            m->sent = packet;
        } else {
            av_packet_free(&packet);
        }
    }
}

static enum AVPixelFormat only_d3d11(AVCodecContext *decoder, const enum AVPixelFormat *formats) {
    for (; *formats != AV_PIX_FMT_NONE; formats++) {
        if (*formats == AV_PIX_FMT_D3D11) {
            return *formats;
        }
    }

    // Fails the decoder, so that feather_open_video starts again on the processor.
    decoder->opaque = decoder;

    return AV_PIX_FMT_NONE;
}

static const AVCodec *find_d3d11_decoder(enum AVCodecID id) {
    void *iterator = NULL;
    const AVCodec *codec;

    while ((codec = av_codec_iterate(&iterator))) {
        if (codec->id != id || !av_codec_is_decoder(codec)) {
            continue;
        }

        const AVCodecHWConfig *config;

        for (int i = 0; (config = avcodec_get_hw_config(codec, i)); i++) {
            if (config->device_type == AV_HWDEVICE_TYPE_D3D11VA &&
                (config->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX)) {
                return codec;
            }
        }
    }

    return NULL;
}

static AVBufferRef *wrap_device(ID3D11Device *device) {
    AVBufferRef *reference = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_D3D11VA);

    if (!reference) {
        return NULL;
    }

    AVD3D11VADeviceContext *context = ((AVHWDeviceContext *)reference->data)->hwctx;
    context->device = device;
    ID3D11Device_AddRef(device);

    if (av_hwdevice_ctx_init(reference) < 0) {
        av_buffer_unref(&reference);
    }

    return reference;
}

// `device` is NULL to decode on the processor.
static AVCodecContext *open_decoder(const AVStream *stream, const AVCodec *codec, ID3D11Device *device, int threads) {
    AVCodecContext *decoder = codec ? avcodec_alloc_context3(codec) : NULL;

    if (!decoder || avcodec_parameters_to_context(decoder, stream->codecpar) < 0) {
        avcodec_free_context(&decoder);

        return NULL;
    }

    decoder->pkt_timebase = stream->time_base;
    decoder->thread_count = threads;

    if (device) {
        decoder->hw_device_ctx = wrap_device(device);
        decoder->get_format = only_d3d11;
        decoder->extra_hw_frames = HELD_PICTURES;

        if (!decoder->hw_device_ctx) {
            avcodec_free_context(&decoder);

            return NULL;
        }
    }

    if (avcodec_open2(decoder, codec, NULL) < 0) {
        avcodec_free_context(&decoder);
    }

    return decoder;
}

int32_t feather_open_video(FeatherMedia *m, void *d3d11_device) {
    if (m->opened[VIDEO] || m->stream[VIDEO] < 0) {
        return -1;
    }

    m->opened[VIDEO] = 1;

    const AVStream *stream = m->format->streams[m->stream[VIDEO]];
    enum AVCodecID id = stream->codecpar->codec_id;
    const AVCodec *hardware = d3d11_device ? find_d3d11_decoder(id) : NULL;

    if (hardware) {
        int damage = m->damage;
        m->decoder[VIDEO] = open_decoder(stream, hardware, d3d11_device, 1);

        // Only a decoded picture proves that the card takes this profile and size. A pending seek
        // must not end the probe.
        if (m->decoder[VIDEO] && decode(m, VIDEO, FEATHER_QUIT) == FEATHER_OK && m->frame[VIDEO]->format == AV_PIX_FMT_D3D11) {
            m->has_probed = 1;
            m->produced[VIDEO] = 1;

            return 1;
        }

        avcodec_free_context(&m->decoder[VIDEO]);
        av_frame_unref(m->frame[VIDEO]);

        if (stopped(m, FEATHER_QUIT) || feather_seek(m, 0) == FEATHER_LOST) {
            give_up(m, VIDEO);

            return -1;
        }

        // The file is read again from its start, so what was wrong with it is counted again.
        m->damage = damage;
        m->fresh[VIDEO] = 0;
        m->fresh[AUDIO] = 0;
        stream = m->format->streams[m->stream[VIDEO]];
    }

    m->decoder[VIDEO] = open_decoder(stream, avcodec_find_decoder(id), NULL, software_threads());

    if (!m->decoder[VIDEO]) {
        give_up(m, VIDEO);

        return -1;
    }

    return 0;
}

int32_t feather_open_audio(FeatherMedia *m, int32_t rate, int32_t channels, uint32_t channel_mask) {
    if (m->opened[AUDIO] || m->stream[AUDIO] < 0) {
        return -1;
    }

    m->opened[AUDIO] = 1;

    const AVStream *stream = file_of(m, AUDIO)->streams[m->stream[AUDIO]];
    m->decoder[AUDIO] = open_decoder(stream, avcodec_find_decoder(stream->codecpar->codec_id), NULL, 1);
    m->out_rate = rate;

    if (!channel_mask || av_channel_layout_from_mask(&m->out_layout, channel_mask) < 0 ||
        m->out_layout.nb_channels != channels) {
        av_channel_layout_uninit(&m->out_layout);
        av_channel_layout_default(&m->out_layout, channels);
    }

    if (!m->decoder[AUDIO]) {
        give_up(m, AUDIO);

        return -1;
    }

    return 0;
}

static int is_rgb(const AVPixFmtDescriptor *format) {
    return (format->flags & (AV_PIX_FMT_FLAG_RGB | AV_PIX_FMT_FLAG_PAL)) != 0;
}

// Converts a picture from the processor's decoder to NV12 or P010, the formats that the video
// processor of every graphics card takes.
static AVFrame *convert(FeatherMedia *m, const AVFrame *source, int matrix, int full_range) {
    const AVPixFmtDescriptor *format = av_pix_fmt_desc_get(source->format);

    if (!format) {
        return NULL;
    }

    enum AVPixelFormat target = format->comp[0].depth > 8 ? AV_PIX_FMT_P010LE : AV_PIX_FMT_NV12;
    int columns = FFALIGN(source->width, 2);
    int rows = FFALIGN(source->height, 2);
    int size = av_image_get_buffer_size(target, columns, rows, 64);

    if (size < 0) {
        return NULL;
    }

    if (!m->pool || m->pool_size != (size_t)size) {
        av_buffer_pool_uninit(&m->pool);
        m->pool = av_buffer_pool_init(size, NULL);
        m->pool_size = size;
    }

    AVFrame *picture = av_frame_alloc();

    if (!picture || !m->pool || !(picture->buf[0] = av_buffer_pool_get(m->pool)) ||
        av_image_fill_arrays(picture->data, picture->linesize, picture->buf[0]->data, target, columns, rows, 64) < 0) {
        av_frame_free(&picture);

        return NULL;
    }

    m->converter = sws_getCachedContext(m->converter, source->width, source->height, source->format, source->width,
                                        source->height, target, SWS_BILINEAR, NULL, NULL, NULL);

    if (!m->converter) {
        av_frame_free(&picture);

        return NULL;
    }

    const int *coefficients = sws_getCoefficients(matrix == 2020  ? SWS_CS_BT2020
                                                  : matrix == 709 ? SWS_CS_ITU709
                                                                  : SWS_CS_ITU601);

    // A picture that was not converted in full would show what the buffer held before.
    if (sws_setColorspaceDetails(m->converter, coefficients, is_rgb(format) || full_range, coefficients, full_range, 0,
                                 1 << 16, 1 << 16) < 0 ||
        sws_scale(m->converter, (const uint8_t *const *)source->data, source->linesize, 0, source->height,
                  picture->data, picture->linesize) != source->height) {
        av_frame_free(&picture);

        return NULL;
    }

    picture->format = target;
    picture->width = columns;
    picture->height = rows;

    return picture;
}

// What a decoded picture says about itself, apart from where its pixels are.
static void describe_picture(const FeatherMedia *m, AVFrame *frame, FeatherPicture *out) {
    AVStream *stream = m->format->streams[m->stream[VIDEO]];
    memset(out, 0, sizeof(*out));
    out->time = frame_time(m, VIDEO, frame);
    out->duration = frame->duration > 0 ? frame->duration * av_q2d(stream->time_base) : m->frame_duration;
    out->width = frame->width;
    out->height = frame->height;

    AVRational aspect = av_guess_sample_aspect_ratio(m->format, stream, frame);
    out->sar_num = aspect.num > 0 && aspect.den > 0 ? aspect.num : 1;
    out->sar_den = aspect.num > 0 && aspect.den > 0 ? aspect.den : 1;

    switch (frame->colorspace) {
    case AVCOL_SPC_BT2020_NCL:
    case AVCOL_SPC_BT2020_CL:
        out->matrix = 2020;
        break;
    case AVCOL_SPC_BT709:
        out->matrix = 709;
        break;
    case AVCOL_SPC_BT470BG:
    case AVCOL_SPC_SMPTE170M:
    case AVCOL_SPC_SMPTE240M:
    case AVCOL_SPC_FCC:
        out->matrix = 601;
        break;
    default:
        // Untagged files: by convention HD is BT.709 and smaller is BT.601.
        out->matrix = frame->height > 576 || frame->width > 1024 ? 709 : 601;
        break;
    }

    out->full_range = frame->color_range == AVCOL_RANGE_JPEG || frame->format == AV_PIX_FMT_YUVJ420P ||
                      frame->format == AV_PIX_FMT_YUVJ422P || frame->format == AV_PIX_FMT_YUVJ444P;

    const AVPixFmtDescriptor *format = av_pix_fmt_desc_get(frame->format);

    // What `convert` makes of it.
    if (format && is_rgb(format)) {
        out->matrix = 709;
        out->full_range = 0;
    }

    out->transfer = frame->color_trc == AVCOL_TRC_SMPTE2084      ? 1
                    : frame->color_trc == AVCOL_TRC_ARIB_STD_B67 ? 2
                                                                 : 0;
    out->top_left_chroma = frame->chroma_location == AVCHROMA_LOC_TOPLEFT;

    const AVFrameSideData *matrix = av_frame_get_side_data(frame, AV_FRAME_DATA_DISPLAYMATRIX);
    out->rotation = matrix ? rotation_of((const int32_t *)matrix->data, matrix->size) : m->rotation;

    if (frame->flags & AV_FRAME_FLAG_INTERLACED) {
        out->interlaced = frame->flags & AV_FRAME_FLAG_TOP_FIELD_FIRST ? 1 : 2;
    }

    out->key = (frame->flags & AV_FRAME_FLAG_KEY) != 0;
}

// Hands out a picture on the graphics card. Returns 0 without the memory for that.
static int hand_out_texture(AVFrame *frame, FeatherPicture *out) {
    AVFrame *held = av_frame_alloc();

    if (!held) {
        return 0;
    }

    av_frame_move_ref(held, frame);

    D3D11_TEXTURE2D_DESC description;
    ID3D11Texture2D_GetDesc((ID3D11Texture2D *)held->data[0], &description);
    out->frame = held;
    out->texture = held->data[0];
    out->slice = (int32_t)(intptr_t)held->data[1];
    out->columns = description.Width;
    out->rows = description.Height;
    out->left = (int32_t)held->crop_left;
    out->top = (int32_t)held->crop_top;
    out->ten_bit = description.Format != DXGI_FORMAT_NV12;

    return 1;
}

// Hands out a picture in memory. Returns 0 when it cannot be converted.
static int hand_out_pixels(FeatherMedia *m, AVFrame *frame, FeatherPicture *out) {
    AVFrame *held = convert(m, frame, out->matrix, out->full_range);
    av_frame_unref(frame);

    if (!held) {
        return 0;
    }

    out->frame = held;
    out->pixels = held->data[0];
    out->pitch = held->linesize[0];
    out->columns = held->width;
    out->rows = held->height;
    out->ten_bit = held->format == AV_PIX_FMT_P010LE;

    return 1;
}

int32_t feather_next_picture(FeatherMedia *m, FeatherPicture *out) {
    if (!m->decoder[VIDEO]) {
        return FEATHER_END;
    }

    for (;;) {
        if (!m->has_probed) {
            int result = decode(m, VIDEO, FEATHER_QUIT | FEATHER_SEEK);

            if (result == FEATHER_FAILED) {
                give_up(m, VIDEO);
            }

            if (result != FEATHER_OK) {
                return result;
            }
        }

        m->has_probed = 0;

        AVFrame *frame = m->frame[VIDEO];
        describe_picture(m, frame, out);
        m->next_time[VIDEO] = out->time + out->duration;

        if (frame->format == AV_PIX_FMT_D3D11) {
            if (!hand_out_texture(frame, out)) {
                give_up(m, VIDEO);

                return FEATHER_FAILED;
            }
        } else if (!hand_out_pixels(m, frame, out)) {
            m->damage++;
            continue;
        }

        m->produced[VIDEO] = 1;

        return FEATHER_OK;
    }
}

void feather_picture_free(void *frame) {
    AVFrame *held = frame;
    av_frame_free(&held);
}

// Whether the resampler was set up for sound like this frame.
static int fits_resampler(const FeatherMedia *m, const AVFrame *frame, const AVChannelLayout *layout) {
    return m->resampler && m->in_rate == frame->sample_rate && m->in_format == frame->format &&
           !av_channel_layout_compare(&m->in_layout, layout);
}

static int set_up_resampler(FeatherMedia *m, const AVFrame *frame, const AVChannelLayout *layout) {
    swr_free(&m->resampler);
    m->in_rate = frame->sample_rate;
    m->in_format = frame->format;

    if (av_channel_layout_copy(&m->in_layout, layout) < 0 ||
        swr_alloc_set_opts2(&m->resampler, &m->out_layout, AV_SAMPLE_FMT_FLT, m->out_rate, &m->in_layout,
                            frame->format, frame->sample_rate, 0, NULL) < 0 ||
        swr_init(m->resampler) < 0) {
        swr_free(&m->resampler);

        return -1;
    }

    return 0;
}

// Converts a frame, or takes out what the resampler holds back when `frame` is NULL. Returns the
// number of frames, or a negative number on failure.
static int resample(FeatherMedia *m, const AVFrame *frame) {
    int input = frame ? frame->nb_samples : 0;
    int capacity = swr_get_out_samples(m->resampler, input);

    if (capacity < 0) {
        return -1;
    }

    if (capacity > m->samples_capacity) {
        av_freep(&m->samples);
        m->samples = av_malloc_array(capacity, sizeof(float) * m->out_layout.nb_channels);
        m->samples_capacity = m->samples ? capacity : 0;

        if (!m->samples) {
            return -1;
        }
    }

    if (!capacity) {
        return 0;
    }

    uint8_t *target = (uint8_t *)m->samples;

    return swr_convert(m->resampler, &target, m->samples_capacity,
                       frame ? (const uint8_t *const *)frame->extended_data : NULL, input);
}

static int32_t hand_out_sound(FeatherMedia *m, FeatherSound *out, int frames, double time) {
    out->samples = m->samples;
    out->count = frames * m->out_layout.nb_channels;
    out->time = time;
    m->sound_time = time + (double)frames / m->out_rate;
    m->produced[AUDIO] = 1;

    return FEATHER_OK;
}

static int32_t fail_sound(FeatherMedia *m) {
    swr_free(&m->resampler);
    give_up(m, AUDIO);

    return FEATHER_FAILED;
}

// The next sound at normal speed.
static int32_t next_sound(FeatherMedia *m, FeatherSound *out) {
    if (!m->decoder[AUDIO]) {
        return FEATHER_END;
    }

    for (;;) {
        if (!m->pending_sound) {
            int result = decode(m, AUDIO, FEATHER_QUIT | FEATHER_SEEK);

            if (result == FEATHER_END && m->resampler) {
                // The resampler still holds the last samples.
                int frames = resample(m, NULL);
                swr_free(&m->resampler);

                if (frames > 0) {
                    return hand_out_sound(m, out, frames, m->sound_time);
                }
            }

            if (result == FEATHER_FAILED) {
                return fail_sound(m);
            }

            if (result != FEATHER_OK) {
                return result;
            }
        }

        m->pending_sound = 0;
        AVFrame *frame = m->frame[AUDIO];
        const AVChannelLayout *layout = &frame->ch_layout;
        // It owns no memory, so nothing has to free it.
        AVChannelLayout usual;

        if (layout->order == AV_CHANNEL_ORDER_UNSPEC) {
            av_channel_layout_default(&usual, layout->nb_channels);
            layout = &usual;
        }

        if (!fits_resampler(m, frame, layout)) {
            // The end of the old format comes first. This frame waits for the next call.
            int tail = m->resampler ? resample(m, NULL) : 0;
            swr_free(&m->resampler);

            if (tail > 0) {
                m->pending_sound = 1;

                return hand_out_sound(m, out, tail, m->sound_time);
            }

            if (set_up_resampler(m, frame, layout) < 0) {
                return fail_sound(m);
            }
        }

        double start = frame_time(m, AUDIO, frame);
        m->next_time[AUDIO] = start + (double)frame->nb_samples / frame->sample_rate;
        // The resampler holds back some samples, so the output starts that much before this frame.
        double time = start - (double)swr_get_delay(m->resampler, 1000000) / 1000000;
        int frames = resample(m, frame);
        av_frame_unref(frame);

        if (frames < 0) {
            return fail_sound(m);
        }

        if (frames > 0) {
            return hand_out_sound(m, out, frames, time);
        }
    }
}

static int set_up_tempo(FeatherMedia *m) {
    char layout[64];
    char source[192];
    char tempo[32];
    AVFilterContext *stretch = NULL;

    av_channel_layout_describe(&m->out_layout, layout, sizeof(layout));
    snprintf(source, sizeof(source), "sample_rate=%d:sample_fmt=flt:channel_layout=%s:time_base=1/%d", m->out_rate,
             layout, m->out_rate);
    snprintf(tempo, sizeof(tempo), "tempo=%f", m->speed);
    m->tempo = avfilter_graph_alloc();

    if (!m->tempo ||
        avfilter_graph_create_filter(&m->tempo_source, avfilter_get_by_name("abuffer"), NULL, source, NULL,
                                     m->tempo) < 0 ||
        avfilter_graph_create_filter(&stretch, avfilter_get_by_name("atempo"), NULL, tempo, NULL, m->tempo) < 0 ||
        avfilter_graph_create_filter(&m->tempo_sink, avfilter_get_by_name("abuffersink"), NULL, NULL, NULL,
                                     m->tempo) < 0 ||
        avfilter_link(m->tempo_source, 0, stretch, 0) < 0 || avfilter_link(stretch, 0, m->tempo_sink, 0) < 0 ||
        avfilter_graph_config(m->tempo, NULL) < 0) {
        drop_tempo(m);

        return 0;
    }

    return 1;
}

static int feed_tempo(FeatherMedia *m, const FeatherSound *sound) {
    int frames = sound->count / m->out_layout.nb_channels;

    if (!m->tempo) {
        if (!set_up_tempo(m)) {
            return 0;
        }

        m->tempo_start = sound->time;
        m->tempo_in = 0;
        m->tempo_out = 0;
    }

    AVFrame *frame = m->tempo_frame;
    av_frame_unref(frame);
    frame->format = AV_SAMPLE_FMT_FLT;
    frame->sample_rate = m->out_rate;
    frame->nb_samples = frames;
    frame->pts = m->tempo_in;
    // The frame does not own the samples, so the filter copies them.
    frame->data[0] = (uint8_t *)sound->samples;
    m->tempo_in += frames;

    return av_channel_layout_copy(&frame->ch_layout, &m->out_layout) >= 0 &&
           av_buffersrc_write_frame(m->tempo_source, frame) >= 0;
}

// Tells the filter that no more sound comes, so that it gives what it holds.
static int end_tempo(FeatherMedia *m) {
    m->tempo_ended = 1;

    return av_buffersrc_add_frame(m->tempo_source, NULL) >= 0;
}

int32_t feather_next_sound(FeatherMedia *m, FeatherSound *out) {
    if (m->speed == 1) {
        return next_sound(m, out);
    }

    if (!m->tempo_frame && !(m->tempo_frame = av_frame_alloc())) {
        return fail_sound(m);
    }

    for (;;) {
        if (m->tempo) {
            AVFrame *stretched = m->tempo_frame;
            av_frame_unref(stretched);
            int got = av_buffersink_get_frame(m->tempo_sink, stretched);

            if (got >= 0) {
                out->samples = (const float *)stretched->data[0];
                out->count = stretched->nb_samples * m->out_layout.nb_channels;
                out->time = m->tempo_start + (double)m->tempo_out * m->speed / m->out_rate;
                m->tempo_out += stretched->nb_samples;

                return FEATHER_OK;
            }

            if (got != AVERROR(EAGAIN) && got != AVERROR_EOF) {
                return fail_sound(m);
            }

            if (got == AVERROR_EOF) {
                if (!m->has_held) {
                    return FEATHER_END;
                }

                FeatherSound next = m->held;
                drop_tempo(m);

                if (!feed_tempo(m, &next)) {
                    return fail_sound(m);
                }

                continue;
            }
        }

        FeatherSound sound;
        int32_t result = next_sound(m, &sound);

        if (result == FEATHER_END && m->tempo) {
            if (!end_tempo(m)) {
                return fail_sound(m);
            }

            continue;
        }

        if (result != FEATHER_OK) {
            return result;
        }

        // The filter counts samples and knows no gaps, so a jump of the timestamps starts a new one.
        // `sound` stays valid until the next call of next_sound.
        if (m->tempo && fabs(sound.time - m->tempo_start - (double)m->tempo_in / m->out_rate) > 0.02) {
            m->held = sound;
            m->has_held = 1;

            if (!end_tempo(m)) {
                return fail_sound(m);
            }

            continue;
        }

        if (!feed_tempo(m, &sound)) {
            return fail_sound(m);
        }
    }
}

void feather_set_speed(FeatherMedia *m, double speed) {
    m->speed = speed;
    drop_tempo(m);
}

void feather_set_skip(FeatherMedia *m, int32_t skip) {
    m->skip = skip == FEATHER_SKIP_MOST   ? AVDISCARD_NONKEY
              : skip == FEATHER_SKIP_SOME ? AVDISCARD_NONREF
                                          : AVDISCARD_DEFAULT;
}

int32_t feather_select_sound(FeatherMedia *m, int32_t index) {
    // A separate sound file is there to be played.
    if (m->sound) {
        return index == feather_sound_stream(m);
    }

    if (!m->format || index < 0 || index >= (int)FFMIN(m->format->nb_streams, TRACKS)) {
        return 0;
    }

    const AVStream *stream = m->format->streams[index];

    if (stream->codecpar->codec_type != AVMEDIA_TYPE_AUDIO) {
        return 0;
    }

    if (index == m->stream[AUDIO]) {
        return 1;
    }

    if (m->opened[AUDIO]) {
        AVCodecContext *decoder = open_decoder(stream, avcodec_find_decoder(stream->codecpar->codec_id), NULL, 1);

        if (!decoder) {
            return 0;
        }

        clear_queue(m, AUDIO);
        avcodec_free_context(&m->decoder[AUDIO]);
        m->decoder[AUDIO] = decoder;
        av_frame_unref(m->frame[AUDIO]);
        swr_free(&m->resampler);
        drop_tempo(m);
        m->pending_sound = 0;
        // A track that ends early has ended, not failed.
        m->produced[AUDIO] = 1;
    }

    m->stream[AUDIO] = index;
    discard_other_streams(m);

    return 1;
}

int32_t feather_select_pictures(FeatherMedia *m, int32_t index) {
    avcodec_free_context(&m->picture_decoder);
    m->picture_stream = -1;

    if (!m->format) {
        return index < 0;
    }

    if (index >= 0 && index < (int)FFMIN(m->format->nb_streams, TRACKS)) {
        const AVStream *stream = m->format->streams[index];
        const AVCodecDescriptor *codec = avcodec_descriptor_get(stream->codecpar->codec_id);

        if (codec && codec->type == AVMEDIA_TYPE_SUBTITLE && (codec->props & AV_CODEC_PROP_BITMAP_SUB)) {
            m->picture_decoder = open_decoder(stream, avcodec_find_decoder(codec->id), NULL, 1);
        }

        if (m->picture_decoder) {
            m->picture_decoder->max_pixels = PICTURE_PIXELS;
            m->picture_stream = index;
        }
    }

    discard_other_streams(m);

    return index < 0 || m->picture_stream == index;
}

static int seek_file(AVFormatContext *format, int64_t target) {
    // Some demuxers report success for a file that cannot move at all.
    if (!(format->pb->seekable & AVIO_SEEKABLE_NORMAL)) {
        return 0;
    }

    return avformat_seek_file(format, -1, INT64_MIN, target, target, 0) >= 0 ||
           av_seek_frame(format, -1, target, AVSEEK_FLAG_BACKWARD) >= 0;
}

void feather_aim(FeatherMedia *m, double seconds) {
    m->target = seconds;
    m->covered = -DBL_MAX;
}

int32_t feather_seek(FeatherMedia *m, double seconds) {
    int32_t result = FEATHER_MOVED;

    // A server that was gone can be there again.
    if (!m->format && !(m->reader_count && reopen(m))) {
        return FEATHER_LOST;
    }

    for (int i = 0; i < m->reader_count; i++) {
        AVIOContext *file = m->file[i];

        // The seek may find its place in the buffer, and what comes after that is tried again too.
        if (file->error) {
            file->error = 0;
            m->readers[i].jump(m->readers[i].source, file->pos);
        }
    }

    int64_t target = llround(raw_time(m, seconds + m->start) * AV_TIME_BASE);

    int moved = seek_file(m->format, target) && (!m->sound || seek_file(m->sound, target));

    // A demuxer that a newer seek cut short can have lost its index, and does not say so.
    if (!moved || (stopped(m, FEATHER_SEEK) && is_lost(m))) {
        // A failed seek leaves the file at no known place.
        result = reopen(m) ? FEATHER_AT_START : FEATHER_LOST;
        seconds = 0;
    }

    for (int kind = 0; kind < 2; kind++) {
        clear_queue(m, kind);

        if (m->decoder[kind]) {
            avcodec_flush_buffers(m->decoder[kind]);
        }

        av_frame_unref(m->frame[kind]);
        m->fresh[kind] = 1;
        m->next_time[kind] = seconds;
    }

    // A flush leaves the pages of DVB and PGS in their decoders, which would show or hide others here.
    if (m->format && m->picture_decoder) {
        feather_select_pictures(m, m->picture_stream);
    }

    av_packet_free(&m->sent);
    swr_free(&m->resampler);
    drop_tempo(m);
    clear_subtitles(m);
    memset(m->times, 0, sizeof(m->times));
    m->read_to = seconds;
    feather_aim(m, seconds);
    feather_set_skip(m, FEATHER_SKIP_NOTHING);
    m->pending_sound = 0;
    m->has_probed = 0;
    memset(m->at_end, 0, sizeof(m->at_end));

    return result;
}

int32_t feather_damage(const FeatherMedia *m) {
    return m->damage;
}
