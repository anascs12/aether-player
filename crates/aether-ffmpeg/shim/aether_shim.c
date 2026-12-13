/*
 * aether_shim.c — implementation of aether_shim.h on top of FFmpeg (>= 6.1)
 * and, optionally, libass (AE_HAVE_LIBASS).
 *
 * This file is the only place in Aether Player that touches FFmpeg structs.
 */
#include "aether_shim.h"

#include <libavcodec/avcodec.h>
#include <libavfilter/avfilter.h>
#include <libavfilter/buffersink.h>
#include <libavfilter/buffersrc.h>
#include <libavformat/avformat.h>
#include <libavutil/channel_layout.h>
#include <libavutil/display.h>
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
#include <libavutil/opt.h>
#include <libavutil/pixdesc.h>
#include <libavutil/avstring.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>

#include <errno.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

#ifdef AE_HAVE_LIBASS
#include <ass/ass.h>
#endif

static void copy_str(char *dst, size_t n, const char *src) {
    if (!n) return;
    snprintf(dst, n, "%s", src ? src : "");
}

static int32_t kind_of(enum AVMediaType t) {
    switch (t) {
    case AVMEDIA_TYPE_VIDEO: return AE_KIND_VIDEO;
    case AVMEDIA_TYPE_AUDIO: return AE_KIND_AUDIO;
    case AVMEDIA_TYPE_SUBTITLE: return AE_KIND_SUBTITLE;
    case AVMEDIA_TYPE_ATTACHMENT: return AE_KIND_ATTACHMENT;
    case AVMEDIA_TYPE_DATA: return AE_KIND_DATA;
    default: return AE_KIND_UNKNOWN;
    }
}

static enum AVMediaType media_of(int32_t kind) {
    switch (kind) {
    case AE_KIND_VIDEO: return AVMEDIA_TYPE_VIDEO;
    case AE_KIND_AUDIO: return AVMEDIA_TYPE_AUDIO;
    case AE_KIND_SUBTITLE: return AVMEDIA_TYPE_SUBTITLE;
    default: return AVMEDIA_TYPE_UNKNOWN;
    }
}

/* ---- errors / logging / version ---------------------------------------- */
int ae_err_eof(void) { return AVERROR_EOF; }
int ae_err_eagain(void) { return AVERROR(EAGAIN); }
int ae_err_exit(void) { return AVERROR_EXIT; }
void ae_strerror(int code, char *buf, size_t len) {
    if (av_strerror(code, buf, len) < 0) snprintf(buf, len, "error %d", code);
}

static AeLogFn g_log_fn;
static volatile int g_log_max = AV_LOG_ERROR;

static void log_cb(void *avcl, int level, const char *fmt, va_list vl) {
    AeLogFn fn = g_log_fn;
    if (!fn || level > g_log_max) return;
    static _Thread_local int print_prefix = 1;
    char line[1024];
    av_log_format_line2(avcl, level, fmt, vl, line, sizeof line, &print_prefix);
    size_t n = strlen(line);
    while (n && (line[n - 1] == '\n' || line[n - 1] == '\r')) line[--n] = 0;
    if (n) fn(level, line);
}

void ae_set_log(AeLogFn fn, int max_level) {
    g_log_max = max_level;
    g_log_fn = fn;
    av_log_set_level(max_level);
    av_log_set_callback(fn ? log_cb : av_log_default_callback);
}

#define VER(v) AV_VERSION_MAJOR(v), AV_VERSION_MINOR(v), AV_VERSION_MICRO(v)
void ae_versions(char *buf, size_t len) {
    snprintf(buf, len,
             "libavcodec %u.%u.%u, libavformat %u.%u.%u, libavutil %u.%u.%u, "
             "libswscale %u.%u.%u, libswresample %u.%u.%u, libavfilter %u.%u.%u",
             VER(avcodec_version()), VER(avformat_version()), VER(avutil_version()),
             VER(swscale_version()), VER(swresample_version()), VER(avfilter_version()));
}
const char *ae_ffmpeg_configuration(void) { return avcodec_configuration(); }
const char *ae_ffmpeg_license(void) { return avcodec_license(); }

/* ---- capability discovery ----------------------------------------------- */
int ae_next_decoder(void **state, AeCodecDesc *out) {
    const AVCodec *c;
    while ((c = av_codec_iterate(state))) {
        if (!av_codec_is_decoder(c)) continue;
        out->name = c->name;
        out->long_name = c->long_name ? c->long_name : "";
        out->kind = kind_of(c->type);
        out->hw_capable = avcodec_get_hw_config(c, 0) != NULL;
        return 1;
    }
    return 0;
}

int ae_next_demuxer(void **state, AeDemuxerDesc *out) {
    const AVInputFormat *f = av_demuxer_iterate(state);
    if (!f) return 0;
    out->name = f->name;
    out->long_name = f->long_name ? f->long_name : "";
    out->extensions = f->extensions;
    return 1;
}

const char *ae_next_input_protocol(void **state) { return avio_enum_protocols(state, 0); }

const char *ae_next_hw_device_type(int *state) {
    enum AVHWDeviceType t = av_hwdevice_iterate_types((enum AVHWDeviceType)*state);
    *state = (int)t;
    return t == AV_HWDEVICE_TYPE_NONE ? NULL : av_hwdevice_get_type_name(t);
}

/* ---- input / demux -------------------------------------------------------- */
struct AeInput {
    AVFormatContext *fmt;
};

static int interrupt_cb(void *opaque) {
    const volatile int32_t *flag = opaque;
    return flag && *flag != 0;
}

/* Protocols a top-level URL and anything it references (playlists, HLS
 * segments...) may use. Excludes e.g. `pipe`, `concat`, `subfile`, `fd`. */
static const char *PROTOCOL_WHITELIST =
    "file,http,https,tcp,tls,crypto,httpproxy,rtp,rtsp,rtsps,srtp,udp,udplite,"
    "rtmp,rtmps,rtmpt,rtmpts,mmsh,mmst,ftp,sftp,smb,data,hls";

int ae_input_open(const char *url, const AeOpenOptions *opts, AeInput **out) {
    *out = NULL;
    AVFormatContext *fmt = avformat_alloc_context();
    if (!fmt) return AVERROR(ENOMEM);
    fmt->interrupt_callback.callback = interrupt_cb;
    fmt->interrupt_callback.opaque = (void *)(opts ? opts->interrupt_flag : NULL);

    AVDictionary *d = NULL;
    av_dict_set(&d, "protocol_whitelist", PROTOCOL_WHITELIST, 0);
    if (opts && opts->io_timeout_us > 0) av_dict_set_int(&d, "rw_timeout", opts->io_timeout_us, 0);
    if (opts && opts->reconnect && (!strncmp(url, "http://", 7) || !strncmp(url, "https://", 8))) {
        av_dict_set(&d, "reconnect", "1", 0);
        av_dict_set(&d, "reconnect_streamed", "1", 0);
        av_dict_set(&d, "reconnect_on_network_error", "1", 0);
        av_dict_set(&d, "reconnect_delay_max", "8", 0);
    }
    if (opts && opts->user_agent) av_dict_set(&d, "user_agent", opts->user_agent, 0);
    const AVInputFormat *ifmt = NULL;
    if (opts && opts->format_hint) ifmt = av_find_input_format(opts->format_hint);

    int r = avformat_open_input(&fmt, url, ifmt, &d);
    av_dict_free(&d);
    if (r < 0) return r; /* fmt is freed by avformat_open_input on failure */

    r = avformat_find_stream_info(fmt, NULL);
    if (r < 0) {
        avformat_close_input(&fmt);
        return r;
    }
    AeInput *in = av_mallocz(sizeof *in);
    if (!in) {
        avformat_close_input(&fmt);
        return AVERROR(ENOMEM);
    }
    in->fmt = fmt;
    *out = in;
    return 0;
}

void ae_input_close(AeInput **in) {
    if (!in || !*in) return;
    avformat_close_input(&(*in)->fmt);
    av_freep(in);
}

int64_t ae_input_duration_us(const AeInput *in) { return in->fmt->duration; }
int64_t ae_input_start_time_us(const AeInput *in) { return in->fmt->start_time; }
int64_t ae_input_bit_rate(const AeInput *in) { return in->fmt->bit_rate; }
const char *ae_input_format_name(const AeInput *in) { return in->fmt->iformat->name; }
const char *ae_input_format_long_name(const AeInput *in) {
    return in->fmt->iformat->long_name ? in->fmt->iformat->long_name : "";
}
int32_t ae_input_is_seekable(const AeInput *in) {
    if (in->fmt->iformat->flags & AVFMT_NOTIMESTAMPS) return 0;
    if (!in->fmt->pb) return 1; /* demuxers that do their own I/O (rtsp...) */
    return (in->fmt->pb->seekable & AVIO_SEEKABLE_NORMAL) ? 1 : 0;
}
int32_t ae_input_nb_streams(const AeInput *in) { return (int32_t)in->fmt->nb_streams; }

static int32_t rotation_of(const AVCodecParameters *p) {
    const AVPacketSideData *sd = av_packet_side_data_get(p->coded_side_data, p->nb_coded_side_data,
                                                         AV_PKT_DATA_DISPLAYMATRIX);
    if (!sd || sd->size < 9 * 4) return 0;
    double theta = -round(av_display_rotation_get((const int32_t *)sd->data));
    theta -= 360 * floor(theta / 360 + 0.9 / 360);
    int r = (int)(round(theta / 90.0) * 90) % 360;
    return r < 0 ? r + 360 : r;
}

int ae_input_stream_info(const AeInput *in, int32_t index, AeStreamInfo *out) {
    if (index < 0 || (unsigned)index >= in->fmt->nb_streams) return AVERROR(EINVAL);
    const AVStream *s = in->fmt->streams[index];
    const AVCodecParameters *p = s->codecpar;
    memset(out, 0, sizeof *out);
    out->index = index;
    out->kind = kind_of(p->codec_type);
    out->codec_id = (int32_t)p->codec_id;
    out->tb_num = s->time_base.num;
    out->tb_den = s->time_base.den;
    out->start_time = s->start_time;
    out->duration = s->duration;
    out->bit_rate = p->bit_rate;
    out->nb_frames = s->nb_frames;
    out->width = p->width;
    out->height = p->height;
    AVRational fr = s->avg_frame_rate.num && s->avg_frame_rate.den ? s->avg_frame_rate : s->r_frame_rate;
    out->fr_num = fr.num;
    out->fr_den = fr.den;
    AVRational sar = av_guess_sample_aspect_ratio(in->fmt, (AVStream *)s, NULL);
    out->sar_num = sar.num;
    out->sar_den = sar.den;
    out->sample_rate = p->sample_rate;
    out->channels = p->ch_layout.nb_channels;
    int d = 0;
    if (s->disposition & AV_DISPOSITION_DEFAULT) d |= AE_DISP_DEFAULT;
    if (s->disposition & AV_DISPOSITION_FORCED) d |= AE_DISP_FORCED;
    if (s->disposition & AV_DISPOSITION_HEARING_IMPAIRED) d |= AE_DISP_HEARING_IMPAIRED;
    if (s->disposition & AV_DISPOSITION_VISUAL_IMPAIRED) d |= AE_DISP_VISUAL_IMPAIRED;
    if (s->disposition & AV_DISPOSITION_ATTACHED_PIC) d |= AE_DISP_ATTACHED_PIC;
    if (s->disposition & AV_DISPOSITION_COMMENT) d |= AE_DISP_COMMENT;
    out->disposition = d;
    out->bits_per_raw_sample = p->bits_per_raw_sample;
    out->color_range = (int32_t)p->color_range;
    out->color_space = (int32_t)p->color_space;
    out->color_primaries = (int32_t)p->color_primaries;
    out->color_trc = (int32_t)p->color_trc;
    out->rotation_deg = rotation_of(p);
    const AVCodecDescriptor *desc = avcodec_descriptor_get(p->codec_id);
    out->subtitle_bitmap = desc && (desc->props & AV_CODEC_PROP_BITMAP_SUB) ? 1 : 0;
    copy_str(out->codec_name, sizeof out->codec_name, avcodec_get_name(p->codec_id));
    copy_str(out->codec_long_name, sizeof out->codec_long_name, desc ? desc->long_name : NULL);
    copy_str(out->profile, sizeof out->profile, avcodec_profile_name(p->codec_id, p->profile));
    if (p->codec_type == AVMEDIA_TYPE_VIDEO)
        copy_str(out->pix_fmt, sizeof out->pix_fmt, av_get_pix_fmt_name((enum AVPixelFormat)p->format));
    if (p->codec_type == AVMEDIA_TYPE_AUDIO) {
        copy_str(out->sample_fmt, sizeof out->sample_fmt,
                 av_get_sample_fmt_name((enum AVSampleFormat)p->format));
        if (av_channel_layout_describe(&p->ch_layout, out->channel_layout, sizeof out->channel_layout) < 0)
            out->channel_layout[0] = 0;
    }
    const AVDictionaryEntry *e = av_dict_get(s->metadata, "language", NULL, 0);
    copy_str(out->language, sizeof out->language, e ? e->value : NULL);
    e = av_dict_get(s->metadata, "title", NULL, 0);
    copy_str(out->title, sizeof out->title, e ? e->value : NULL);
    return 0;
}

int ae_input_best_stream(AeInput *in, int32_t kind, int32_t related) {
    return av_find_best_stream(in->fmt, media_of(kind), -1, related, NULL, 0);
}

int ae_input_metadata(const AeInput *in, int32_t stream, int32_t *state, const char **key,
                      const char **value) {
    const AVDictionary *dict;
    if (stream < 0) dict = in->fmt->metadata;
    else if ((unsigned)stream < in->fmt->nb_streams) dict = in->fmt->streams[stream]->metadata;
    else return 0;
    const AVDictionaryEntry *e = NULL;
    for (int32_t i = 0; i <= *state; i++) {
        e = av_dict_iterate(dict, e);
        if (!e) return 0;
    }
    (*state)++;
    *key = e->key;
    *value = e->value;
    return 1;
}

int32_t ae_input_nb_chapters(const AeInput *in) { return (int32_t)in->fmt->nb_chapters; }

int ae_input_chapter(const AeInput *in, int32_t i, AeChapter *out) {
    if (i < 0 || (unsigned)i >= in->fmt->nb_chapters) return AVERROR(EINVAL);
    const AVChapter *c = in->fmt->chapters[i];
    out->start_us = av_rescale_q(c->start, c->time_base, AV_TIME_BASE_Q);
    out->end_us = av_rescale_q(c->end, c->time_base, AV_TIME_BASE_Q);
    const AVDictionaryEntry *e = av_dict_get(c->metadata, "title", NULL, 0);
    out->title = e ? e->value : NULL;
    return 0;
}

void ae_input_set_discard(AeInput *in, int32_t stream, int32_t discard) {
    if (stream < 0 || (unsigned)stream >= in->fmt->nb_streams) return;
    in->fmt->streams[stream]->discard = discard ? AVDISCARD_ALL : AVDISCARD_DEFAULT;
}

int ae_input_read(AeInput *in, AePacket *pkt) {
    av_packet_unref(pkt);
    return av_read_frame(in->fmt, pkt);
}

int ae_input_seek(AeInput *in, int64_t ts_us, int32_t forward) {
    int r;
    if (forward) r = avformat_seek_file(in->fmt, -1, ts_us, ts_us, INT64_MAX, 0);
    else r = avformat_seek_file(in->fmt, -1, INT64_MIN, ts_us, ts_us, 0);
    if (r < 0) /* no keyframe on the requested side: take the nearest one */
        r = avformat_seek_file(in->fmt, -1, INT64_MIN, ts_us, INT64_MAX, 0);
    return r;
}

int ae_input_attached_pic(const AeInput *in, int32_t stream, AePacket *pkt) {
    if (stream < 0 || (unsigned)stream >= in->fmt->nb_streams) return AVERROR(EINVAL);
    const AVStream *s = in->fmt->streams[stream];
    if (!(s->disposition & AV_DISPOSITION_ATTACHED_PIC) || !s->attached_pic.size)
        return AVERROR(ENOENT);
    av_packet_unref(pkt);
    return av_packet_ref(pkt, &s->attached_pic);
}

int ae_input_attachment(const AeInput *in, int32_t stream, const char **filename,
                        const char **mimetype, const uint8_t **data, int32_t *len) {
    if (stream < 0 || (unsigned)stream >= in->fmt->nb_streams) return 0;
    const AVStream *s = in->fmt->streams[stream];
    const AVCodecParameters *p = s->codecpar;
    if (p->codec_type != AVMEDIA_TYPE_ATTACHMENT || !p->extradata || p->extradata_size <= 0) return 0;
    const AVDictionaryEntry *e = av_dict_get(s->metadata, "filename", NULL, 0);
    *filename = e ? e->value : "";
    e = av_dict_get(s->metadata, "mimetype", NULL, 0);
    *mimetype = e ? e->value : "";
    *data = p->extradata;
    *len = p->extradata_size;
    return 1;
}

/* ---- packets ------------------------------------------------------------- */
AePacket *ae_packet_alloc(void) { return av_packet_alloc(); }
void ae_packet_free(AePacket **pkt) { av_packet_free(pkt); }
void ae_packet_unref(AePacket *pkt) { av_packet_unref(pkt); }
void ae_packet_info(const AePacket *pkt, AePacketInfo *out) {
    out->pts = pkt->pts;
    out->dts = pkt->dts;
    out->duration = pkt->duration;
    out->pos = pkt->pos;
    out->stream_index = pkt->stream_index;
    out->size = pkt->size;
    out->keyframe = (pkt->flags & AV_PKT_FLAG_KEY) ? 1 : 0;
    out->corrupt = (pkt->flags & AV_PKT_FLAG_CORRUPT) ? 1 : 0;
    out->data = pkt->data;
}

/* ---- decoding --------------------------------------------------------- */
struct AeDecoder {
    AVCodecContext *ctx;
    enum AVPixelFormat hw_pix_fmt;
    const char *hw_name;
    int hw_active;
    int hw_failed;
    AVFrame *tmp;
};

static enum AVPixelFormat get_hw_format(AVCodecContext *ctx, const enum AVPixelFormat *fmts) {
    const AeDecoder *d = ctx->opaque;
    for (const enum AVPixelFormat *p = fmts; *p != AV_PIX_FMT_NONE; p++)
        if (*p == d->hw_pix_fmt) return *p;
    /* The hardware cannot decode this stream (profile, size...): use software. */
    for (const enum AVPixelFormat *p = fmts; *p != AV_PIX_FMT_NONE; p++) {
        const AVPixFmtDescriptor *desc = av_pix_fmt_desc_get(*p);
        if (desc && !(desc->flags & AV_PIX_FMT_FLAG_HWACCEL)) return *p;
    }
    return AV_PIX_FMT_NONE;
}

static const enum AVHWDeviceType PLATFORM_HW[] = {
#if defined(__APPLE__)
    AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
#elif defined(_WIN32)
    AV_HWDEVICE_TYPE_D3D11VA, AV_HWDEVICE_TYPE_DXVA2, AV_HWDEVICE_TYPE_CUDA,
#else
    AV_HWDEVICE_TYPE_VAAPI, AV_HWDEVICE_TYPE_CUDA,
#endif
    AV_HWDEVICE_TYPE_NONE};

static int try_hw(AeDecoder *d, const AVCodec *codec, enum AVHWDeviceType type) {
    for (int i = 0;; i++) {
        const AVCodecHWConfig *cfg = avcodec_get_hw_config(codec, i);
        if (!cfg) return 0;
        if (!(cfg->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) || cfg->device_type != type)
            continue;
        AVBufferRef *dev = NULL;
        if (av_hwdevice_ctx_create(&dev, type, NULL, NULL, 0) < 0) return 0;
        d->ctx->hw_device_ctx = dev; /* ownership moves to the codec context */
        d->hw_pix_fmt = cfg->pix_fmt;
        d->hw_name = av_hwdevice_get_type_name(type);
        d->ctx->get_format = get_hw_format;
        return 1;
    }
}

struct AeCodecPar {
    AVCodecParameters *par;
    AVRational tb;
};

int ae_codecpar_get(const AeInput *in, int32_t stream, AeCodecPar **out) {
    *out = NULL;
    if (stream < 0 || (unsigned)stream >= in->fmt->nb_streams) return AVERROR(EINVAL);
    AeCodecPar *p = av_mallocz(sizeof *p);
    if (!p) return AVERROR(ENOMEM);
    p->par = avcodec_parameters_alloc();
    int r = p->par ? avcodec_parameters_copy(p->par, in->fmt->streams[stream]->codecpar) : AVERROR(ENOMEM);
    if (r < 0) {
        avcodec_parameters_free(&p->par);
        av_free(p);
        return r;
    }
    p->tb = in->fmt->streams[stream]->time_base;
    *out = p;
    return 0;
}

void ae_codecpar_free(AeCodecPar **p) {
    if (!p || !*p) return;
    avcodec_parameters_free(&(*p)->par);
    av_freep(p);
}

int ae_decoder_open_par(const AeCodecPar *par, const AeDecoderOptions *opts, AeDecoder **out) {
    *out = NULL;
    const AVCodec *codec = avcodec_find_decoder(par->par->codec_id);
    if (!codec) return AVERROR_DECODER_NOT_FOUND;
    AeDecoder *d = av_mallocz(sizeof *d);
    if (!d) return AVERROR(ENOMEM);
    d->hw_pix_fmt = AV_PIX_FMT_NONE;
    d->ctx = avcodec_alloc_context3(codec);
    d->tmp = av_frame_alloc();
    int r;
    if (!d->ctx || !d->tmp) {
        r = AVERROR(ENOMEM);
        goto fail;
    }
    if ((r = avcodec_parameters_to_context(d->ctx, par->par)) < 0) goto fail;
    d->ctx->pkt_timebase = par->tb;
    d->ctx->opaque = d;
    d->ctx->thread_count = opts ? opts->threads : 0;
    if (opts && opts->low_delay) d->ctx->flags |= AV_CODEC_FLAG_LOW_DELAY;
    if (opts && opts->skip_loop_filter) d->ctx->skip_loop_filter = AVDISCARD_NONREF;

    if (opts && opts->hwaccel && codec->type == AVMEDIA_TYPE_VIDEO) {
        if (opts->hw_device && *opts->hw_device) {
            enum AVHWDeviceType t = av_hwdevice_find_type_by_name(opts->hw_device);
            if (t != AV_HWDEVICE_TYPE_NONE) try_hw(d, codec, t);
        } else {
            for (int i = 0; PLATFORM_HW[i] != AV_HWDEVICE_TYPE_NONE; i++)
                if (try_hw(d, codec, PLATFORM_HW[i])) break;
        }
    }
    AVDictionary *o = NULL;
    if (!d->ctx->thread_count) av_dict_set(&o, "threads", "auto", 0);
    if (opts && opts->sub_charenc && *opts->sub_charenc && codec->type == AVMEDIA_TYPE_SUBTITLE)
        av_dict_set(&o, "sub_charenc", opts->sub_charenc, 0);
    r = avcodec_open2(d->ctx, codec, &o);
    av_dict_free(&o);
    if (r < 0) goto fail;
    *out = d;
    return 0;
fail:
    avcodec_free_context(&d->ctx);
    av_frame_free(&d->tmp);
    av_free(d);
    return r;
}

int ae_decoder_open(const AeInput *in, int32_t stream, const AeDecoderOptions *opts, AeDecoder **out) {
    AeCodecPar *par = NULL;
    int r = ae_codecpar_get(in, stream, &par);
    if (r < 0) {
        *out = NULL;
        return r;
    }
    r = ae_decoder_open_par(par, opts, out);
    ae_codecpar_free(&par);
    return r;
}

void ae_decoder_close(AeDecoder **dec) {
    if (!dec || !*dec) return;
    avcodec_free_context(&(*dec)->ctx);
    av_frame_free(&(*dec)->tmp);
    av_freep(dec);
}

const char *ae_decoder_hw_name(const AeDecoder *d) { return d->hw_active ? d->hw_name : NULL; }
const char *ae_decoder_name(const AeDecoder *d) { return d->ctx->codec ? d->ctx->codec->name : ""; }
void ae_decoder_dims(const AeDecoder *d, int32_t *w, int32_t *h) {
    *w = d->ctx->width;
    *h = d->ctx->height;
}
const uint8_t *ae_decoder_subtitle_header(const AeDecoder *d, int32_t *len) {
    *len = d->ctx->subtitle_header_size;
    return d->ctx->subtitle_header;
}

int ae_decoder_send(AeDecoder *d, const AePacket *pkt) { return avcodec_send_packet(d->ctx, pkt); }

int ae_decoder_receive(AeDecoder *d, AeFrame *out) {
    if (d->hw_pix_fmt == AV_PIX_FMT_NONE) return avcodec_receive_frame(d->ctx, out);
    int r = avcodec_receive_frame(d->ctx, d->tmp);
    if (r < 0) return r;
    av_frame_unref(out);
    if (d->tmp->format == d->hw_pix_fmt) {
        r = av_hwframe_transfer_data(out, d->tmp, 0);
        if (r < 0) {
            d->hw_failed++;
            av_frame_unref(d->tmp);
            return r;
        }
        av_frame_copy_props(out, d->tmp);
        d->hw_active = 1;
        av_frame_unref(d->tmp);
    } else {
        av_frame_move_ref(out, d->tmp);
    }
    return 0;
}

void ae_decoder_flush(AeDecoder *d) { avcodec_flush_buffers(d->ctx); }
int32_t ae_decoder_hw_failed(const AeDecoder *d) { return d->hw_failed; }

struct AeSubtitle {
    AVSubtitle sub;
};

int ae_decoder_decode_subtitle(AeDecoder *d, const AePacket *pkt, AeSubtitle **out) {
    *out = NULL;
    AVPacket *empty = NULL;
    if (!pkt) {
        empty = av_packet_alloc();
        if (!empty) return AVERROR(ENOMEM);
        pkt = empty;
    }
    AeSubtitle *s = av_mallocz(sizeof *s);
    if (!s) {
        av_packet_free(&empty);
        return AVERROR(ENOMEM);
    }
    int got = 0;
    int r = avcodec_decode_subtitle2(d->ctx, &s->sub, &got, pkt);
    av_packet_free(&empty);
    if (r < 0 || !got) {
        if (got) avsubtitle_free(&s->sub);
        av_free(s);
        return r < 0 ? r : 0;
    }
    *out = s;
    return 1;
}

void ae_subtitle_free(AeSubtitle **sub) {
    if (!sub || !*sub) return;
    avsubtitle_free(&(*sub)->sub);
    av_freep(sub);
}

void ae_subtitle_info(const AeSubtitle *s, AeSubtitleInfo *out) {
    out->pts_us = s->sub.pts;
    out->start_ms = s->sub.start_display_time;
    out->end_ms = s->sub.end_display_time == UINT32_MAX ? -1 : (int64_t)s->sub.end_display_time;
    out->nb_rects = (int32_t)s->sub.num_rects;
}

int ae_subtitle_rect(const AeSubtitle *s, int32_t i, AeSubtitleRect *out) {
    if (i < 0 || (unsigned)i >= s->sub.num_rects) return AVERROR(EINVAL);
    const AVSubtitleRect *r = s->sub.rects[i];
    memset(out, 0, sizeof *out);
    switch (r->type) {
    case SUBTITLE_BITMAP: out->kind = AE_SUB_BITMAP; break;
    case SUBTITLE_TEXT: out->kind = AE_SUB_TEXT; break;
    case SUBTITLE_ASS: out->kind = AE_SUB_ASS; break;
    default: out->kind = 0; break;
    }
    out->x = r->x;
    out->y = r->y;
    out->w = r->w;
    out->h = r->h;
    out->nb_colors = r->nb_colors;
    out->linesize = r->linesize[0];
    out->indices = r->data[0];
    out->palette = (const uint32_t *)r->data[1];
    out->text = r->text;
    out->ass = r->ass;
    return 0;
}

/* ---- frames ------------------------------------------------------------ */
AeFrame *ae_frame_alloc(void) { return av_frame_alloc(); }
void ae_frame_free(AeFrame **f) { av_frame_free(f); }
void ae_frame_unref(AeFrame *f) { av_frame_unref(f); }
int ae_frame_ref(AeFrame *dst, const AeFrame *src) {
    av_frame_unref(dst);
    return av_frame_ref(dst, src);
}

static int32_t layout_of(int fmt) {
    switch (fmt) {
    case AV_PIX_FMT_YUV420P: return AE_PIX_YUV420P;
    case AV_PIX_FMT_YUVJ420P: return AE_PIX_YUVJ420P;
    case AV_PIX_FMT_NV12: return AE_PIX_NV12;
#if AV_HAVE_BIGENDIAN
    case AV_PIX_FMT_YUV420P10BE: return AE_PIX_YUV420P10;
    case AV_PIX_FMT_P010BE: return AE_PIX_P010;
#else
    case AV_PIX_FMT_YUV420P10LE: return AE_PIX_YUV420P10;
    case AV_PIX_FMT_P010LE: return AE_PIX_P010;
#endif
    case AV_PIX_FMT_RGBA: return AE_PIX_RGBA;
    default: return AE_PIX_OTHER;
    }
}

static enum AVPixelFormat av_of_layout(int32_t layout) {
    switch (layout) {
    case AE_PIX_YUV420P: return AV_PIX_FMT_YUV420P;
    case AE_PIX_NV12: return AV_PIX_FMT_NV12;
    case AE_PIX_YUV420P10: return AV_PIX_FMT_YUV420P10;
    case AE_PIX_P010: return AV_PIX_FMT_P010;
    case AE_PIX_RGBA: return AV_PIX_FMT_RGBA;
    default: return AV_PIX_FMT_NONE;
    }
}

int ae_pix_fmt_traits(int32_t fmt, int32_t *is_rgb, int32_t *depth, int32_t *has_alpha) {
    const AVPixFmtDescriptor *d = av_pix_fmt_desc_get((enum AVPixelFormat)fmt);
    if (!d) return AVERROR(EINVAL);
    *is_rgb = (d->flags & AV_PIX_FMT_FLAG_RGB) != 0;
    *depth = d->comp[0].depth;
    *has_alpha = (d->flags & AV_PIX_FMT_FLAG_ALPHA) != 0;
    return 0;
}

void ae_video_frame_info(const AeFrame *f, AeVideoFrameInfo *out) {
    memset(out, 0, sizeof *out);
    out->width = f->width;
    out->height = f->height;
    out->av_format = f->format;
    out->layout = layout_of(f->format);
    out->color_range = (int32_t)f->color_range;
    out->color_space = (int32_t)f->colorspace;
    out->color_primaries = (int32_t)f->color_primaries;
    out->color_trc = (int32_t)f->color_trc;
    out->sar_num = f->sample_aspect_ratio.num;
    out->sar_den = f->sample_aspect_ratio.den;
    out->interlaced = (f->flags & AV_FRAME_FLAG_INTERLACED) ? 1 : 0;
    out->top_field_first = (f->flags & AV_FRAME_FLAG_TOP_FIELD_FIRST) ? 1 : 0;
    out->keyframe = (f->flags & AV_FRAME_FLAG_KEY) ? 1 : 0;
    out->pts = f->best_effort_timestamp != AV_NOPTS_VALUE ? f->best_effort_timestamp : f->pts;
    out->duration = f->duration;
    for (int i = 0; i < 4; i++) {
        out->data[i] = f->data[i];
        out->linesize[i] = f->linesize[i];
    }
}

void ae_audio_frame_info(const AeFrame *f, AeAudioFrameInfo *out) {
    out->pts = f->best_effort_timestamp != AV_NOPTS_VALUE ? f->best_effort_timestamp : f->pts;
    out->nb_samples = f->nb_samples;
    out->sample_rate = f->sample_rate;
    out->channels = f->ch_layout.nb_channels;
}

void ae_frame_set_pts(AeFrame *f, int64_t pts) {
    f->pts = pts;
    f->best_effort_timestamp = pts;
}

struct AeSws {
    struct SwsContext *sws;
};

static int is_yuvj(int fmt) {
    return fmt == AV_PIX_FMT_YUVJ420P || fmt == AV_PIX_FMT_YUVJ422P || fmt == AV_PIX_FMT_YUVJ444P ||
           fmt == AV_PIX_FMT_YUVJ440P || fmt == AV_PIX_FMT_YUVJ411P;
}

int ae_video_convert(AeSws **cache, const AeFrame *src, int32_t dst_layout, int32_t dst_w, int32_t dst_h,
                     AeFrame *dst) {
    enum AVPixelFormat dfmt = av_of_layout(dst_layout);
    if (dfmt == AV_PIX_FMT_NONE || src->width <= 0 || src->height <= 0) return AVERROR(EINVAL);
    if (dst_w <= 0) dst_w = src->width;
    if (dst_h <= 0) dst_h = src->height;
    if (!*cache) {
        *cache = av_mallocz(sizeof **cache);
        if (!*cache) return AVERROR(ENOMEM);
    }
    AeSws *c = *cache;
    c->sws = sws_getCachedContext(c->sws, src->width, src->height, (enum AVPixelFormat)src->format, dst_w,
                                  dst_h, dfmt, SWS_BILINEAR | SWS_ACCURATE_RND, NULL, NULL, NULL);
    if (!c->sws) return AVERROR(EINVAL);
    const AVPixFmtDescriptor *sd = av_pix_fmt_desc_get((enum AVPixelFormat)src->format);
    int src_rgb = sd && (sd->flags & AV_PIX_FMT_FLAG_RGB);
    if (dfmt == AV_PIX_FMT_RGBA && !src_rgb) {
        /* Honour the source matrix and range when producing RGB (cover art, thumbnails). */
        int spc = src->colorspace == AVCOL_SPC_UNSPECIFIED ? (src->height > 576 ? SWS_CS_ITU709 : SWS_CS_ITU601)
                                                           : (int)src->colorspace;
        const int *coefs = sws_getCoefficients(spc);
        int full = src->color_range == AVCOL_RANGE_JPEG || is_yuvj(src->format);
        sws_setColorspaceDetails(c->sws, coefs, full, sws_getCoefficients(SWS_CS_DEFAULT), 1, 0, 1 << 16,
                                 1 << 16);
    }
    av_frame_unref(dst);
    dst->format = dfmt;
    dst->width = dst_w;
    dst->height = dst_h;
    int r = av_frame_get_buffer(dst, 0);
    if (r < 0) return r;
    r = sws_scale(c->sws, (const uint8_t *const *)src->data, src->linesize, 0, src->height, dst->data,
                  dst->linesize);
    if (r < 0) {
        av_frame_unref(dst);
        return r;
    }
    av_frame_copy_props(dst, src);
    if (dfmt != AV_PIX_FMT_RGBA) {
        if (is_yuvj(src->format)) dst->color_range = AVCOL_RANGE_MPEG; /* swscale converted the range */
        if (src_rgb) {
            dst->colorspace = AVCOL_SPC_BT470BG;
            dst->color_range = AVCOL_RANGE_MPEG;
        }
    }
    return 0;
}

int ae_write_image(const AeFrame *src, const char *codec_name, int32_t dst_w, int32_t dst_h, const char *path) {
    const AVCodec *codec = avcodec_find_encoder_by_name(codec_name);
    if (!codec) return AVERROR_ENCODER_NOT_FOUND;
    int is_png = !strcmp(codec_name, "png");
    enum AVPixelFormat pf = is_png ? AV_PIX_FMT_RGB24 : AV_PIX_FMT_YUVJ420P;
    if (dst_w <= 0) dst_w = src->width;
    if (dst_h <= 0) dst_h = src->height;
    if (!is_png) { /* 4:2:0 JPEG wants even dimensions */
        dst_w &= ~1;
        dst_h &= ~1;
    }
    if (dst_w <= 0 || dst_h <= 0) return AVERROR(EINVAL);
    struct SwsContext *sws = sws_getContext(src->width, src->height, (enum AVPixelFormat)src->format, dst_w, dst_h,
                                            pf, SWS_BICUBIC | SWS_ACCURATE_RND, NULL, NULL, NULL);
    AVFrame *conv = av_frame_alloc();
    AVCodecContext *enc = avcodec_alloc_context3(codec);
    AVPacket *pkt = av_packet_alloc();
    FILE *fp = NULL;
    int r = AVERROR(ENOMEM);
    if (!sws || !conv || !enc || !pkt) goto end;
    {
        int spc = src->colorspace == AVCOL_SPC_UNSPECIFIED ? (src->height > 576 ? SWS_CS_ITU709 : SWS_CS_ITU601)
                                                           : (int)src->colorspace;
        int full = src->color_range == AVCOL_RANGE_JPEG || is_yuvj(src->format);
        sws_setColorspaceDetails(sws, sws_getCoefficients(spc), full, sws_getCoefficients(SWS_CS_DEFAULT), 1, 0,
                                 1 << 16, 1 << 16);
    }
    conv->format = pf;
    conv->width = dst_w;
    conv->height = dst_h;
    if ((r = av_frame_get_buffer(conv, 0)) < 0) goto end;
    if ((r = sws_scale(sws, (const uint8_t *const *)src->data, src->linesize, 0, src->height, conv->data,
                       conv->linesize)) < 0)
        goto end;
    enc->width = dst_w;
    enc->height = dst_h;
    enc->pix_fmt = pf;
    enc->time_base = (AVRational){1, 25};
    enc->color_range = AVCOL_RANGE_JPEG;
    if (!is_png) {
        enc->flags |= AV_CODEC_FLAG_QSCALE;
        enc->global_quality = FF_QP2LAMBDA * 3;
    }
    if ((r = avcodec_open2(enc, codec, NULL)) < 0) goto end;
    conv->pts = 0;
    if ((r = avcodec_send_frame(enc, conv)) < 0) goto end;
    if ((r = avcodec_send_frame(enc, NULL)) < 0) goto end;
    if ((r = avcodec_receive_packet(enc, pkt)) < 0) goto end;
    fp = fopen(path, "wb");
    if (!fp) {
        r = AVERROR(errno);
        goto end;
    }
    if (fwrite(pkt->data, 1, (size_t)pkt->size, fp) != (size_t)pkt->size) r = AVERROR(EIO);
    else r = 0;
    if (fclose(fp) != 0 && r == 0) r = AVERROR(EIO);
end:
    sws_freeContext(sws);
    av_frame_free(&conv);
    avcodec_free_context(&enc);
    av_packet_free(&pkt);
    return r;
}

void ae_sws_free(AeSws **cache) {
    if (!cache || !*cache) return;
    sws_freeContext((*cache)->sws);
    av_freep(cache);
}

/* ---- audio resampling ------------------------------------------------------ */
struct AeResampler {
    SwrContext *swr;
    int out_rate;
    AVChannelLayout out_layout;
    AVChannelLayout in_layout;
    int in_rate;
    int in_fmt;
};

int ae_resampler_new(int32_t out_rate, int32_t out_channels, AeResampler **out) {
    *out = NULL;
    if (out_rate <= 0 || out_channels <= 0) return AVERROR(EINVAL);
    AeResampler *r = av_mallocz(sizeof *r);
    if (!r) return AVERROR(ENOMEM);
    r->out_rate = out_rate;
    av_channel_layout_default(&r->out_layout, out_channels);
    r->in_fmt = -1;
    *out = r;
    return 0;
}

void ae_resampler_free(AeResampler **r) {
    if (!r || !*r) return;
    swr_free(&(*r)->swr);
    av_channel_layout_uninit(&(*r)->out_layout);
    av_channel_layout_uninit(&(*r)->in_layout);
    av_freep(r);
}

static int resampler_setup(AeResampler *r, const AVFrame *in) {
    AVChannelLayout layout = {0};
    if (in->ch_layout.order == AV_CHANNEL_ORDER_UNSPEC || in->ch_layout.nb_channels <= 0)
        av_channel_layout_default(&layout, in->ch_layout.nb_channels > 0 ? in->ch_layout.nb_channels : 2);
    else
        av_channel_layout_copy(&layout, &in->ch_layout);
    if (r->swr && r->in_rate == in->sample_rate && r->in_fmt == in->format &&
        !av_channel_layout_compare(&r->in_layout, &layout)) {
        av_channel_layout_uninit(&layout);
        return 0;
    }
    swr_free(&r->swr);
    int e = swr_alloc_set_opts2(&r->swr, &r->out_layout, AV_SAMPLE_FMT_FLT, r->out_rate, &layout,
                                (enum AVSampleFormat)in->format, in->sample_rate, 0, NULL);
    if (e >= 0) e = swr_init(r->swr);
    av_channel_layout_uninit(&r->in_layout);
    r->in_layout = layout;
    r->in_rate = in->sample_rate;
    r->in_fmt = in->format;
    if (e < 0) swr_free(&r->swr);
    return e;
}

int ae_resampler_out_capacity(AeResampler *r, const AeFrame *in) {
    int64_t delay = r->swr ? swr_get_delay(r->swr, in->sample_rate > 0 ? in->sample_rate : r->out_rate) : 0;
    int rate = in->sample_rate > 0 ? in->sample_rate : r->out_rate;
    return (int)av_rescale_rnd(delay + in->nb_samples, r->out_rate, rate, AV_ROUND_UP) + 256;
}

int ae_resampler_convert(AeResampler *r, const AeFrame *in, float *out, int32_t capacity) {
    uint8_t *o[1] = {(uint8_t *)out};
    if (!in) return r->swr ? swr_convert(r->swr, o, capacity, NULL, 0) : 0;
    int e = resampler_setup(r, in);
    if (e < 0) return e;
    return swr_convert(r->swr, o, capacity, (const uint8_t **)in->extended_data, in->nb_samples);
}

/* ---- audio filter graph ----------------------------------------------------- */
struct AeAFilter {
    AVFilterGraph *graph;
    AVFilterContext *src, *sink;
    AVChannelLayout layout;
    int rate;
    int64_t next_pts;
    AVFrame *pending;
    int pending_off;
};

void ae_afilter_free(AeAFilter **f) {
    if (!f || !*f) return;
    avfilter_graph_free(&(*f)->graph);
    av_frame_free(&(*f)->pending);
    av_channel_layout_uninit(&(*f)->layout);
    av_freep(f);
}

int ae_afilter_new(int32_t rate, int32_t channels, const char *desc, AeAFilter **out) {
    *out = NULL;
    AeAFilter *f = av_mallocz(sizeof *f);
    if (!f) return AVERROR(ENOMEM);
    f->rate = rate;
    av_channel_layout_default(&f->layout, channels);
    f->graph = avfilter_graph_alloc();
    f->pending = av_frame_alloc();
    AVFilterInOut *outputs = avfilter_inout_alloc(), *inputs = avfilter_inout_alloc();
    int r = AVERROR(ENOMEM);
    if (!f->graph || !f->pending || !outputs || !inputs) goto end;
    char layout[64], args[256];
    av_channel_layout_describe(&f->layout, layout, sizeof layout);
    snprintf(args, sizeof args, "time_base=1/%d:sample_rate=%d:sample_fmt=flt:channel_layout=%s", rate, rate,
             layout);
    if ((r = avfilter_graph_create_filter(&f->src, avfilter_get_by_name("abuffer"), "in", args, NULL,
                                          f->graph)) < 0)
        goto end;
    if ((r = avfilter_graph_create_filter(&f->sink, avfilter_get_by_name("abuffersink"), "out", NULL, NULL,
                                          f->graph)) < 0)
        goto end;
    char *full = av_asprintf("%s,aformat=sample_fmts=flt:sample_rates=%d:channel_layouts=%s", desc, rate, layout);
    if (!full) {
        r = AVERROR(ENOMEM);
        goto end;
    }
    outputs->name = av_strdup("in");
    outputs->filter_ctx = f->src;
    inputs->name = av_strdup("out");
    inputs->filter_ctx = f->sink;
    r = avfilter_graph_parse_ptr(f->graph, full, &inputs, &outputs, NULL);
    av_free(full);
    if (r >= 0) r = avfilter_graph_config(f->graph, NULL);
end:
    avfilter_inout_free(&inputs);
    avfilter_inout_free(&outputs);
    if (r < 0) ae_afilter_free(&f);
    *out = f;
    return r < 0 ? r : 0;
}

int ae_afilter_push(AeAFilter *f, const float *data, int32_t nb_samples) {
    if (!data) return av_buffersrc_add_frame_flags(f->src, NULL, 0);
    AVFrame *fr = av_frame_alloc();
    if (!fr) return AVERROR(ENOMEM);
    fr->nb_samples = nb_samples;
    fr->format = AV_SAMPLE_FMT_FLT;
    fr->sample_rate = f->rate;
    av_channel_layout_copy(&fr->ch_layout, &f->layout);
    int r = av_frame_get_buffer(fr, 0);
    if (r >= 0) {
        memcpy(fr->data[0], data, (size_t)nb_samples * f->layout.nb_channels * sizeof(float));
        fr->pts = f->next_pts;
        f->next_pts += nb_samples;
        r = av_buffersrc_add_frame_flags(f->src, fr, 0);
    }
    av_frame_free(&fr);
    return r;
}

int ae_afilter_pull(AeAFilter *f, float *out, int32_t capacity) {
    int ch = f->layout.nb_channels, written = 0;
    while (written < capacity) {
        if (f->pending->nb_samples > f->pending_off) {
            int n = f->pending->nb_samples - f->pending_off;
            if (n > capacity - written) n = capacity - written;
            memcpy(out + (size_t)written * ch, (const float *)f->pending->data[0] + (size_t)f->pending_off * ch,
                   (size_t)n * ch * sizeof(float));
            written += n;
            f->pending_off += n;
            continue;
        }
        av_frame_unref(f->pending);
        f->pending_off = 0;
        int r = av_buffersink_get_frame(f->sink, f->pending);
        if (r == AVERROR(EAGAIN) || r == AVERROR_EOF) break;
        if (r < 0) return r;
    }
    return written;
}

/* ---- video filter graph ------------------------------------------------------ */
struct AeVFilter {
    AVFilterGraph *graph;
    AVFilterContext *src, *sink;
};

void ae_vfilter_free(AeVFilter **f) {
    if (!f || !*f) return;
    avfilter_graph_free(&(*f)->graph);
    av_freep(f);
}

int ae_vfilter_new(const AeFrame *first, int32_t tb_num, int32_t tb_den, const char *desc, AeVFilter **out) {
    *out = NULL;
    AeVFilter *f = av_mallocz(sizeof *f);
    if (!f) return AVERROR(ENOMEM);
    f->graph = avfilter_graph_alloc();
    AVFilterInOut *outputs = avfilter_inout_alloc(), *inputs = avfilter_inout_alloc();
    int r = AVERROR(ENOMEM);
    if (!f->graph || !outputs || !inputs) goto end;
    char args[256];
    snprintf(args, sizeof args, "video_size=%dx%d:pix_fmt=%d:time_base=%d/%d:pixel_aspect=%d/%d", first->width,
             first->height, first->format, tb_num, tb_den,
             first->sample_aspect_ratio.num ? first->sample_aspect_ratio.num : 1,
             first->sample_aspect_ratio.den ? first->sample_aspect_ratio.den : 1);
    if ((r = avfilter_graph_create_filter(&f->src, avfilter_get_by_name("buffer"), "in", args, NULL, f->graph)) <
        0)
        goto end;
    if ((r = avfilter_graph_create_filter(&f->sink, avfilter_get_by_name("buffersink"), "out", NULL, NULL,
                                          f->graph)) < 0)
        goto end;
    outputs->name = av_strdup("in");
    outputs->filter_ctx = f->src;
    inputs->name = av_strdup("out");
    inputs->filter_ctx = f->sink;
    r = avfilter_graph_parse_ptr(f->graph, desc, &inputs, &outputs, NULL);
    if (r >= 0) r = avfilter_graph_config(f->graph, NULL);
end:
    avfilter_inout_free(&inputs);
    avfilter_inout_free(&outputs);
    if (r < 0) ae_vfilter_free(&f);
    *out = f;
    return r < 0 ? r : 0;
}

int ae_vfilter_push(AeVFilter *f, AeFrame *frame) { return av_buffersrc_add_frame_flags(f->src, frame, 0); }
int ae_vfilter_pull(AeVFilter *f, AeFrame *out) {
    av_frame_unref(out);
    return av_buffersink_get_frame(f->sink, out);
}

/* ---- libass ------------------------------------------------------------- */
#ifdef AE_HAVE_LIBASS
struct AeAss {
    ASS_Library *lib;
    ASS_Renderer *r;
    int fonts_dirty;
    int force_all;
    int has_style;
    ASS_Style style;
    char font_name[256];
    char style_name[16];
};
struct AeAssTrack {
    ASS_Track *t;
    int native;
};

int32_t ae_ass_available(void) { return 1; }

/* libass prints to stdout by default; route it through the log callback.
 * libass levels: 0 fatal ... 7 debug. */
static void ass_msg_cb(int level, const char *fmt, va_list va, void *data) {
    (void)data;
    AeLogFn fn = g_log_fn;
    int av_level = level <= 1 ? AV_LOG_ERROR : level <= 3 ? AV_LOG_WARNING : level <= 5 ? AV_LOG_INFO : AV_LOG_DEBUG;
    if (!fn || av_level > g_log_max) return;
    char line[1024];
    int n = snprintf(line, sizeof line, "[libass] ");
    vsnprintf(line + n, sizeof line - (size_t)n, fmt, va);
    fn(av_level, line);
}

AeAss *ae_ass_new(void) {
    AeAss *a = av_mallocz(sizeof *a);
    if (!a) return NULL;
    a->lib = ass_library_init();
    if (!a->lib) {
        av_free(a);
        return NULL;
    }
    ass_set_message_cb(a->lib, ass_msg_cb, NULL);
    ass_set_extract_fonts(a->lib, 1);
    a->r = ass_renderer_init(a->lib);
    if (!a->r) {
        ass_library_done(a->lib);
        av_free(a);
        return NULL;
    }
    ass_set_fonts(a->r, NULL, "sans-serif", ASS_FONTPROVIDER_AUTODETECT, NULL, 1);
    return a;
}

void ae_ass_free(AeAss **a) {
    if (!a || !*a) return;
    ass_renderer_done((*a)->r);
    ass_library_done((*a)->lib);
    av_freep(a);
}

static uint32_t to_ass_color(uint32_t rgba) { return (rgba & 0xffffff00u) | (0xffu - (rgba & 0xffu)); }

void ae_ass_configure(AeAss *a, const AeAssStyle *s, double font_scale, int32_t force_all, double line_position) {
    ass_set_font_scale(a->r, font_scale > 0 ? font_scale : 1.0);
    ass_set_line_position(a->r, line_position);
    a->force_all = force_all;
    if (!s) {
        a->has_style = 0;
        return;
    }
    copy_str(a->font_name, sizeof a->font_name, s->font_name && *s->font_name ? s->font_name : "sans-serif");
    copy_str(a->style_name, sizeof a->style_name, "Default");
    memset(&a->style, 0, sizeof a->style);
    a->style.Name = a->style_name;
    a->style.FontName = a->font_name;
    a->style.FontSize = s->font_size > 0 ? s->font_size : 18;
    a->style.PrimaryColour = to_ass_color(s->primary_rgba);
    a->style.SecondaryColour = to_ass_color(s->primary_rgba);
    a->style.OutlineColour = to_ass_color(s->outline_rgba);
    a->style.BackColour = to_ass_color(s->back_rgba);
    a->style.Bold = s->bold ? 1 : 0;
    a->style.ScaleX = 1.0;
    a->style.ScaleY = 1.0;
    a->style.BorderStyle = s->border_style == 3 ? 3 : 1;
    a->style.Outline = s->outline;
    a->style.Shadow = s->shadow;
    a->style.Alignment = 2; /* bottom centre */
    a->style.MarginL = 20;
    a->style.MarginR = 20;
    a->style.MarginV = s->margin_v;
    a->style.Encoding = 1;
    a->has_style = 1;
    ass_set_selective_style_override(a->r, &a->style);
}

AeAssTrack *ae_ass_track_new(AeAss *a, const uint8_t *header, int32_t header_len, int32_t native_ass) {
    AeAssTrack *t = av_mallocz(sizeof *t);
    if (!t) return NULL;
    t->t = ass_new_track(a->lib);
    if (!t->t) {
        av_free(t);
        return NULL;
    }
    if (header && header_len > 0) ass_process_codec_private(t->t, (char *)header, header_len);
    t->native = native_ass;
    return t;
}

void ae_ass_track_free(AeAssTrack **t) {
    if (!t || !*t) return;
    ass_free_track((*t)->t);
    av_freep(t);
}

void ae_ass_track_add(AeAssTrack *t, const char *line, int64_t start_ms, int64_t duration_ms) {
    ass_process_chunk(t->t, (char *)line, (int)strlen(line), start_ms, duration_ms);
}

void ae_ass_track_clear(AeAssTrack *t) { ass_flush_events(t->t); }

const void *ae_ass_render(AeAss *a, AeAssTrack *t, int32_t w, int32_t h, int64_t now_ms, int32_t *changed) {
    if (a->fonts_dirty) {
        ass_set_fonts(a->r, NULL, "sans-serif", ASS_FONTPROVIDER_AUTODETECT, NULL, 1);
        a->fonts_dirty = 0;
    }
    int bits = ASS_OVERRIDE_DEFAULT;
    if (a->has_style && (!t->native || a->force_all))
        bits = ASS_OVERRIDE_FULL_STYLE | ASS_OVERRIDE_BIT_SELECTIVE_FONT_SCALE;
    ass_set_selective_style_override_enabled(a->r, bits);
    ass_set_frame_size(a->r, w, h);
    ass_set_storage_size(a->r, w, h);
    int ch = 0;
    ASS_Image *img = ass_render_frame(a->r, t->t, now_ms, &ch);
    if (changed) *changed = ch;
    return img;
}

const void *ae_ass_image_next(const void *it, AeAssImage *out) {
    const ASS_Image *img = it;
    out->w = img->w;
    out->h = img->h;
    out->stride = img->stride;
    out->dst_x = img->dst_x;
    out->dst_y = img->dst_y;
    out->color = img->color;
    out->bitmap = img->bitmap;
    return img->next;
}

void ae_ass_add_font(AeAss *a, const char *name, const uint8_t *data, int32_t len) {
    ass_add_font(a->lib, name, (const char *)data, len);
    a->fonts_dirty = 1;
}
#else
int32_t ae_ass_available(void) { return 0; }
AeAss *ae_ass_new(void) { return NULL; }
void ae_ass_free(AeAss **a) { (void)a; }
void ae_ass_configure(AeAss *a, const AeAssStyle *s, double fs, int32_t fa, double lp) {
    (void)a; (void)s; (void)fs; (void)fa; (void)lp;
}
AeAssTrack *ae_ass_track_new(AeAss *a, const uint8_t *h, int32_t l, int32_t n) {
    (void)a; (void)h; (void)l; (void)n;
    return NULL;
}
void ae_ass_track_free(AeAssTrack **t) { (void)t; }
void ae_ass_track_add(AeAssTrack *t, const char *l, int64_t s, int64_t d) { (void)t; (void)l; (void)s; (void)d; }
void ae_ass_track_clear(AeAssTrack *t) { (void)t; }
const void *ae_ass_render(AeAss *a, AeAssTrack *t, int32_t w, int32_t h, int64_t n, int32_t *c) {
    (void)a; (void)t; (void)w; (void)h; (void)n;
    if (c) *c = 0;
    return NULL;
}
const void *ae_ass_image_next(const void *it, AeAssImage *out) { (void)it; (void)out; return NULL; }
void ae_ass_add_font(AeAss *a, const char *n, const uint8_t *d, int32_t l) { (void)a; (void)n; (void)d; (void)l; }
#endif
