#define COBJMACROS
#include <d3d11.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avstring.h>
#include <libavutil/avutil.h>
#include <libavutil/channel_layout.h>
#include <libavutil/cpu.h>
#include <libavutil/fifo.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_d3d11va.h>
#include <libavutil/imgutils.h>
#include <libavutil/opt.h>
#include <libavutil/pixdesc.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>

#include "media.h"

#define VIDEO 0
#define AUDIO 1

// A file with badly interleaved streams must not fill the memory.
static const size_t QUEUE_LIMIT[2] = {64 * 1024 * 1024, 8 * 1024 * 1024};

// Surfaces that the player holds: its picture queue, the shown picture and the one being passed on.
#define HELD_PICTURES 6

#define SOFTWARE_THREADS 4

struct WrenMedia {
    AVFormatContext *format;
    // -1 when the file has no such stream or it cannot be decoded.
    int stream[2];
    AVCodecContext *decoder[2];
    AVFifo *queue[2];
    size_t queued[2];
    int at_end;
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
    SwsContext *converter;
    AVBufferPool *pool;
    size_t pool_size;
};

static void clear_queue(WrenMedia *m, int kind) {
    AVPacket *packet;

    while (av_fifo_read(m->queue[kind], &packet, 1) >= 0) {
        av_packet_free(&packet);
    }

    m->queued[kind] = 0;
}

void wren_close(WrenMedia *m) {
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

    swr_free(&m->resampler);
    av_channel_layout_uninit(&m->out_layout);
    av_channel_layout_uninit(&m->in_layout);
    av_freep(&m->samples);
    sws_free_context(&m->converter);
    av_buffer_pool_uninit(&m->pool);
    avformat_close_input(&m->format);
    av_free(m);
}

static WrenMedia *fail(WrenMedia *m, char *error, int size, const char *what, int code) {
    char reason[AV_ERROR_MAX_STRING_SIZE] = "";

    if (code < 0) {
        av_strerror(code, reason, sizeof(reason));
    }

    snprintf(error, size, "%s%s%s", what, reason[0] ? ": " : "", reason);
    wren_close(m);

    return NULL;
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

WrenMedia *wren_open(const char *path, WrenInfo *info, char *error, int32_t error_size) {
    av_log_set_level(AV_LOG_ERROR);

    WrenMedia *m = av_mallocz(sizeof(*m));

    if (!m) {
        return fail(NULL, error, error_size, "Not enough memory", 0);
    }

    for (int kind = 0; kind < 2; kind++) {
        m->stream[kind] = -1;
        m->queue[kind] = av_fifo_alloc2(64, sizeof(AVPacket *), AV_FIFO_FLAG_AUTO_GROW);
        m->frame[kind] = av_frame_alloc();

        if (!m->queue[kind] || !m->frame[kind]) {
            return fail(m, error, error_size, "Not enough memory", 0);
        }
    }

    // A file must not be able to make the player open network addresses, whatever its content claims.
    char *url = av_asprintf("file:%s", path);
    AVDictionary *options = NULL;
    av_dict_set(&options, "protocol_whitelist", "file", 0);
    int result = url ? avformat_open_input(&m->format, url, NULL, &options) : AVERROR(ENOMEM);
    av_dict_free(&options);
    av_free(url);

    if (result < 0) {
        return fail(m, error, error_size, "The file cannot be opened", result);
    }

    result = avformat_find_stream_info(m->format, NULL);

    if (result < 0) {
        return fail(m, error, error_size, "The file cannot be read", result);
    }

    m->stream[VIDEO] = find_video(m->format);
    m->stream[AUDIO] = av_find_best_stream(m->format, AVMEDIA_TYPE_AUDIO, -1, m->stream[VIDEO], NULL, 0);

    if (m->stream[AUDIO] < 0) {
        m->stream[AUDIO] = -1;
    }

    if (m->stream[VIDEO] < 0 && m->stream[AUDIO] < 0) {
        return fail(m, error, error_size, "The file has no picture and no sound", 0);
    }

    for (unsigned i = 0; i < m->format->nb_streams; i++) {
        if ((int)i != m->stream[VIDEO] && (int)i != m->stream[AUDIO]) {
            m->format->streams[i]->discard = AVDISCARD_ALL;
        }
    }

    m->start = m->format->start_time == AV_NOPTS_VALUE ? 0 : (double)m->format->start_time / AV_TIME_BASE;
    m->frame_duration = 1.0 / 25;

    if (m->stream[VIDEO] >= 0) {
        AVRational rate = av_guess_frame_rate(m->format, m->format->streams[m->stream[VIDEO]], NULL);

        if (rate.num > 0 && rate.den > 0 && av_q2d(rate) <= 1000) {
            m->frame_duration = 1.0 / av_q2d(rate);
        }
    }

    info->duration = m->format->duration == AV_NOPTS_VALUE ? -1 : (double)m->format->duration / AV_TIME_BASE;
    info->frame_duration = m->frame_duration;
    info->has_video = m->stream[VIDEO] >= 0;
    info->has_audio = m->stream[AUDIO] >= 0;

    return m;
}

// Gives the next packet of one stream. Reads the file until there is one, and keeps the packets of
// the other stream for later.
static int next_packet(WrenMedia *m, int kind, AVPacket **out) {
    for (;;) {
        if (av_fifo_read(m->queue[kind], out, 1) >= 0) {
            m->queued[kind] -= (*out)->size + sizeof(AVPacket);

            return WREN_OK;
        }

        if (m->at_end) {
            return WREN_END;
        }

        if (m->queued[1 - kind] > QUEUE_LIMIT[1 - kind]) {
            return WREN_BLOCKED;
        }

        AVPacket *packet = av_packet_alloc();
        int result = packet ? av_read_frame(m->format, packet) : AVERROR(ENOMEM);

        if (result < 0) {
            av_packet_free(&packet);

            if (result == AVERROR(EAGAIN)) {
                continue;
            }

            if (result != AVERROR_EOF) {
                m->damage++;
            }

            m->at_end = 1;
            continue;
        }

        int target = packet->stream_index == m->stream[VIDEO]   ? VIDEO
                     : packet->stream_index == m->stream[AUDIO] ? AUDIO
                                                                : -1;

        if (target >= 0 && (packet->flags & AV_PKT_FLAG_CORRUPT)) {
            m->damage++;
        }

        if (target < 0 || av_fifo_write(m->queue[target], &packet, 1) < 0) {
            av_packet_free(&packet);
            continue;
        }

        m->queued[target] += packet->size + sizeof(AVPacket);
    }
}

static int decode(WrenMedia *m, int kind) {
    AVCodecContext *decoder = m->decoder[kind];
    int failures = 0;

    for (;;) {
        // The graphics card refused the format: reading further would not help.
        if (decoder->opaque) {
            return WREN_END;
        }

        int result = avcodec_receive_frame(decoder, m->frame[kind]);

        if (result >= 0) {
            if (m->frame[kind]->decode_error_flags || (m->frame[kind]->flags & AV_FRAME_FLAG_CORRUPT)) {
                m->damage += !m->fresh[kind];
            }

            m->fresh[kind] = 0;

            return WREN_OK;
        }

        if (result == AVERROR_EOF) {
            return WREN_END;
        }

        if (result != AVERROR(EAGAIN)) {
            m->damage += !m->fresh[kind];

            // A decoder that only ever fails must not keep the thread busy for ever.
            if (++failures > 500) {
                return WREN_END;
            }
        }

        AVPacket *packet = NULL;
        int read = next_packet(m, kind, &packet);

        if (read == WREN_BLOCKED) {
            return WREN_BLOCKED;
        }

        if (read == WREN_END) {
            if (avcodec_send_packet(decoder, NULL) == AVERROR_EOF && result != AVERROR(EAGAIN)) {
                return WREN_END;
            }

            continue;
        }

        result = avcodec_send_packet(decoder, packet);
        av_packet_free(&packet);

        if (result < 0 && result != AVERROR(EAGAIN)) {
            m->damage += !m->fresh[kind];
        }
    }
}

static enum AVPixelFormat only_d3d11(AVCodecContext *decoder, const enum AVPixelFormat *formats) {
    for (; *formats != AV_PIX_FMT_NONE; formats++) {
        if (*formats == AV_PIX_FMT_D3D11) {
            return *formats;
        }
    }

    // Fails the decoder, so that wren_open_video starts again on the processor.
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

int32_t wren_open_video(WrenMedia *m, void *d3d11_device) {
    if (m->stream[VIDEO] < 0) {
        return -1;
    }

    const AVStream *stream = m->format->streams[m->stream[VIDEO]];
    enum AVCodecID id = stream->codecpar->codec_id;
    const AVCodec *hardware = d3d11_device ? find_d3d11_decoder(id) : NULL;
    m->fresh[VIDEO] = 1;

    if (hardware) {
        m->decoder[VIDEO] = open_decoder(stream, hardware, d3d11_device, 1);

        // Only a decoded picture proves that the card takes this profile and size.
        if (m->decoder[VIDEO] && decode(m, VIDEO) == WREN_OK && m->frame[VIDEO]->format == AV_PIX_FMT_D3D11) {
            m->has_probed = 1;

            return 1;
        }

        avcodec_free_context(&m->decoder[VIDEO]);
        av_frame_unref(m->frame[VIDEO]);
        wren_seek(m, 0);
        m->damage = 0;
    }

    int threads = av_cpu_count() < SOFTWARE_THREADS ? av_cpu_count() : SOFTWARE_THREADS;
    m->decoder[VIDEO] = open_decoder(stream, avcodec_find_decoder(id), NULL, threads);

    if (!m->decoder[VIDEO]) {
        m->stream[VIDEO] = -1;
        clear_queue(m, VIDEO);

        return -1;
    }

    return 0;
}

int32_t wren_open_audio(WrenMedia *m, int32_t rate, int32_t channels, uint32_t channel_mask) {
    if (m->stream[AUDIO] < 0) {
        return -1;
    }

    const AVStream *stream = m->format->streams[m->stream[AUDIO]];
    m->decoder[AUDIO] = open_decoder(stream, avcodec_find_decoder(stream->codecpar->codec_id), NULL, 1);
    m->fresh[AUDIO] = 1;
    m->out_rate = rate;

    if (!channel_mask || av_channel_layout_from_mask(&m->out_layout, channel_mask) < 0 ||
        m->out_layout.nb_channels != channels) {
        av_channel_layout_uninit(&m->out_layout);
        av_channel_layout_default(&m->out_layout, channels);
    }

    if (!m->decoder[AUDIO]) {
        m->stream[AUDIO] = -1;
        clear_queue(m, AUDIO);

        return -1;
    }

    return 0;
}

static double frame_time(WrenMedia *m, int kind, const AVFrame *frame) {
    if (frame->best_effort_timestamp == AV_NOPTS_VALUE) {
        return m->next_time[kind];
    }

    return frame->best_effort_timestamp * av_q2d(m->format->streams[m->stream[kind]]->time_base) - m->start;
}

// Converts a picture from the processor's decoder to NV12 or P010, the formats that the video
// processor of every graphics card takes.
static AVFrame *convert(WrenMedia *m, const AVFrame *source, int matrix, int full_range) {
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
    int rgb = (format->flags & (AV_PIX_FMT_FLAG_RGB | AV_PIX_FMT_FLAG_PAL)) != 0;
    sws_setColorspaceDetails(m->converter, coefficients, rgb ? 1 : full_range, coefficients, full_range, 0, 1 << 16,
                             1 << 16);
    sws_scale(m->converter, (const uint8_t *const *)source->data, source->linesize, 0, source->height, picture->data,
              picture->linesize);
    picture->format = target;
    picture->width = columns;
    picture->height = rows;

    return picture;
}

int32_t wren_next_picture(WrenMedia *m, WrenPicture *out) {
    if (!m->decoder[VIDEO]) {
        return WREN_END;
    }

    for (;;) {
        if (!m->has_probed) {
            int result = decode(m, VIDEO);

            if (result != WREN_OK) {
                return result;
            }
        }

        m->has_probed = 0;

        AVFrame *frame = m->frame[VIDEO];
        const AVPixFmtDescriptor *format = av_pix_fmt_desc_get(frame->format);
        memset(out, 0, sizeof(*out));
        out->time = frame_time(m, VIDEO, frame);
        m->next_time[VIDEO] = out->time + m->frame_duration;
        out->width = frame->width;
        out->height = frame->height;

        AVRational aspect = av_guess_sample_aspect_ratio(m->format, m->format->streams[m->stream[VIDEO]], frame);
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
        out->transfer = frame->color_trc == AVCOL_TRC_SMPTE2084      ? 1
                        : frame->color_trc == AVCOL_TRC_ARIB_STD_B67 ? 2
                                                                     : 0;
        out->top_left_chroma = frame->chroma_location == AVCHROMA_LOC_TOPLEFT;

        if (frame->format == AV_PIX_FMT_D3D11) {
            D3D11_TEXTURE2D_DESC description;
            ID3D11Texture2D_GetDesc((ID3D11Texture2D *)frame->data[0], &description);
            AVFrame *held = av_frame_alloc();

            if (!held) {
                av_frame_unref(frame);

                return WREN_END;
            }

            av_frame_move_ref(held, frame);
            out->frame = held;
            out->texture = held->data[0];
            out->slice = (int32_t)(intptr_t)held->data[1];
            out->columns = description.Width;
            out->rows = description.Height;
            out->left = (int32_t)held->crop_left;
            out->top = (int32_t)held->crop_top;
            out->ten_bit = description.Format != DXGI_FORMAT_NV12;

            return WREN_OK;
        }

        if (format && (format->flags & (AV_PIX_FMT_FLAG_RGB | AV_PIX_FMT_FLAG_PAL))) {
            out->matrix = 709;
            out->full_range = 0;
        }

        AVFrame *held = convert(m, frame, out->matrix, out->full_range);
        av_frame_unref(frame);

        if (!held) {
            m->damage++;
            continue;
        }

        out->frame = held;
        out->pixels = held->data[0];
        out->pitch = held->linesize[0];
        out->columns = held->width;
        out->rows = held->height;
        out->ten_bit = held->format == AV_PIX_FMT_P010LE;

        return WREN_OK;
    }
}

void wren_picture_free(void *frame) {
    AVFrame *held = frame;
    av_frame_free(&held);
}

static int set_up_resampler(WrenMedia *m, const AVFrame *frame) {
    AVChannelLayout layout = {0};

    if (frame->ch_layout.order == AV_CHANNEL_ORDER_UNSPEC) {
        av_channel_layout_default(&layout, frame->ch_layout.nb_channels);
    } else if (av_channel_layout_copy(&layout, &frame->ch_layout) < 0) {
        return -1;
    }

    if (m->resampler && m->in_rate == frame->sample_rate && m->in_format == frame->format &&
        !av_channel_layout_compare(&m->in_layout, &layout)) {
        av_channel_layout_uninit(&layout);

        return 0;
    }

    swr_free(&m->resampler);
    av_channel_layout_uninit(&m->in_layout);
    m->in_layout = layout;
    m->in_rate = frame->sample_rate;
    m->in_format = frame->format;

    if (swr_alloc_set_opts2(&m->resampler, &m->out_layout, AV_SAMPLE_FMT_FLT, m->out_rate, &m->in_layout,
                            frame->format, frame->sample_rate, 0, NULL) < 0 ||
        swr_init(m->resampler) < 0) {
        swr_free(&m->resampler);

        return -1;
    }

    return 0;
}

int32_t wren_next_sound(WrenMedia *m, WrenSound *out) {
    if (!m->decoder[AUDIO]) {
        return WREN_END;
    }

    for (;;) {
        int result = decode(m, AUDIO);

        if (result != WREN_OK) {
            return result;
        }

        AVFrame *frame = m->frame[AUDIO];

        if (set_up_resampler(m, frame) < 0) {
            m->damage++;
            av_frame_unref(frame);

            return WREN_END;
        }

        // The resampler holds back some samples, so the output starts that much before this frame.
        double time = frame_time(m, AUDIO, frame) - (double)swr_get_delay(m->resampler, 1000000) / 1000000;
        m->next_time[AUDIO] = frame_time(m, AUDIO, frame) + (double)frame->nb_samples / frame->sample_rate;
        int capacity = swr_get_out_samples(m->resampler, frame->nb_samples);

        if (capacity > m->samples_capacity) {
            av_freep(&m->samples);
            m->samples = av_malloc_array(capacity, sizeof(float) * m->out_layout.nb_channels);
            m->samples_capacity = m->samples ? capacity : 0;
        }

        if (!m->samples) {
            av_frame_unref(frame);

            return WREN_END;
        }

        uint8_t *target = (uint8_t *)m->samples;
        int frames = swr_convert(m->resampler, &target, m->samples_capacity, (const uint8_t *const *)frame->extended_data,
                                 frame->nb_samples);
        av_frame_unref(frame);

        if (frames <= 0) {
            continue;
        }

        out->samples = m->samples;
        out->frames = frames;
        out->time = time;

        return WREN_OK;
    }
}

int32_t wren_seek(WrenMedia *m, double seconds) {
    int64_t target = llround((seconds + m->start) * AV_TIME_BASE);
    int result = avformat_seek_file(m->format, -1, INT64_MIN, target, target, 0);

    if (result < 0) {
        result = av_seek_frame(m->format, -1, target, AVSEEK_FLAG_BACKWARD);
    }

    for (int kind = 0; kind < 2; kind++) {
        clear_queue(m, kind);

        if (m->decoder[kind]) {
            avcodec_flush_buffers(m->decoder[kind]);
        }

        m->fresh[kind] = 1;
        m->next_time[kind] = seconds;
    }

    swr_free(&m->resampler);
    av_frame_unref(m->frame[VIDEO]);
    m->has_probed = 0;
    m->at_end = 0;

    return result < 0 ? -1 : 0;
}

int32_t wren_damage(const WrenMedia *m) {
    return m->damage;
}
