/*
 * aether_shim.h — the complete C ABI between Aether Player (Rust) and
 * FFmpeg / libass.
 *
 * Design rules
 *  - Every FFmpeg / libass struct is opaque to Rust. Rust only sees the plain
 *    structs declared in this header, whose layout we control, so the Rust side
 *    is independent of FFmpeg's struct layout and major-version changes.
 *  - Functions returning `int` return >= 0 on success and a negative FFmpeg
 *    AVERROR code on failure (see ae_err_* for the special ones).
 *  - Pointers returned by accessor functions borrow from the object passed in
 *    and are valid until that object is modified or freed.
 *  - Nothing here is thread-safe on a single object; distinct objects may be
 *    used from distinct threads (FFmpeg's own guarantee).
 */
#ifndef AETHER_SHIM_H
#define AETHER_SHIM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct AVPacket AePacket;
typedef struct AVFrame AeFrame;
typedef struct AeInput AeInput;
typedef struct AeDecoder AeDecoder;
typedef struct AeSubtitle AeSubtitle;
typedef struct AeSws AeSws;
typedef struct AeResampler AeResampler;
typedef struct AeAFilter AeAFilter;
typedef struct AeVFilter AeVFilter;
typedef struct AeAss AeAss;
typedef struct AeAssTrack AeAssTrack;
typedef struct AeCodecPar AeCodecPar;

#define AE_NOPTS INT64_MIN

/* ---- errors / logging / version ---------------------------------------- */
int ae_err_eof(void);
int ae_err_eagain(void);
int ae_err_exit(void);
void ae_strerror(int code, char *buf, size_t len);

typedef void (*AeLogFn)(int level, const char *line);
/* Routes av_log output to `fn` for messages at or below `max_level`
 * (FFmpeg levels: 8 fatal, 16 error, 24 warning, 32 info, 40 verbose, 48 debug). */
void ae_set_log(AeLogFn fn, int max_level);
/* "libavcodec 62.11.100, libavformat ..." */
void ae_versions(char *buf, size_t len);
const char *ae_ffmpeg_configuration(void);
const char *ae_ffmpeg_license(void);

/* ---- capability discovery ----------------------------------------------- */
enum { AE_KIND_UNKNOWN = 0, AE_KIND_VIDEO = 1, AE_KIND_AUDIO = 2,
       AE_KIND_SUBTITLE = 3, AE_KIND_ATTACHMENT = 4, AE_KIND_DATA = 5 };

typedef struct AeCodecDesc {
    const char *name;
    const char *long_name;
    int32_t kind;
    int32_t hw_capable; /* decoder advertises hw configs */
} AeCodecDesc;
/* Iterate decoders. *state must start NULL. Returns 0 when exhausted. */
int ae_next_decoder(void **state, AeCodecDesc *out);

typedef struct AeDemuxerDesc {
    const char *name;
    const char *long_name;
    const char *extensions; /* may be NULL */
} AeDemuxerDesc;
int ae_next_demuxer(void **state, AeDemuxerDesc *out);
/* Iterate input protocol names. */
const char *ae_next_input_protocol(void **state);
/* Iterate hw device type names compiled into libavutil. */
const char *ae_next_hw_device_type(int *state);

/* ---- input / demux -------------------------------------------------------- */
typedef struct AeOpenOptions {
    const int32_t *interrupt_flag; /* non-zero value aborts blocking I/O */
    int64_t io_timeout_us;         /* network read timeout, 0 = default */
    int32_t reconnect;             /* http reconnect */
    const char *user_agent;        /* may be NULL */
    const char *format_hint;       /* force demuxer, may be NULL */
} AeOpenOptions;

int ae_input_open(const char *url, const AeOpenOptions *opts, AeInput **out);
void ae_input_close(AeInput **in);

int64_t ae_input_duration_us(const AeInput *in);   /* AE_NOPTS if unknown */
int64_t ae_input_start_time_us(const AeInput *in); /* AE_NOPTS if unknown */
int64_t ae_input_bit_rate(const AeInput *in);
const char *ae_input_format_name(const AeInput *in);
const char *ae_input_format_long_name(const AeInput *in);
int32_t ae_input_is_seekable(const AeInput *in);
int32_t ae_input_nb_streams(const AeInput *in);

enum {
    AE_DISP_DEFAULT = 1 << 0,
    AE_DISP_FORCED = 1 << 1,
    AE_DISP_HEARING_IMPAIRED = 1 << 2,
    AE_DISP_VISUAL_IMPAIRED = 1 << 3,
    AE_DISP_ATTACHED_PIC = 1 << 4,
    AE_DISP_COMMENT = 1 << 5,
};

typedef struct AeStreamInfo {
    int32_t index;
    int32_t kind;
    int32_t codec_id;
    int32_t tb_num, tb_den;
    int64_t start_time; /* stream tb, AE_NOPTS */
    int64_t duration;   /* stream tb, AE_NOPTS */
    int64_t bit_rate;
    int64_t nb_frames;
    int32_t width, height;
    int32_t fr_num, fr_den;
    int32_t sar_num, sar_den;
    int32_t sample_rate, channels;
    int32_t disposition;
    int32_t bits_per_raw_sample;
    int32_t color_range, color_space, color_primaries, color_trc; /* H.273 codes */
    int32_t rotation_deg; /* clockwise rotation to apply for display, 0/90/180/270 */
    int32_t subtitle_bitmap;
    char codec_name[32];
    char codec_long_name[128];
    char profile[48];
    char pix_fmt[32];
    char sample_fmt[16];
    char channel_layout[64];
    char language[16];
    char title[256];
} AeStreamInfo;
int ae_input_stream_info(const AeInput *in, int32_t index, AeStreamInfo *out);
/* av_find_best_stream; returns stream index or negative. */
int ae_input_best_stream(AeInput *in, int32_t kind, int32_t related);
/* Metadata iteration: stream == -1 for container. Returns 0 when exhausted. */
int ae_input_metadata(const AeInput *in, int32_t stream, int32_t *state,
                      const char **key, const char **value);

typedef struct AeChapter {
    int64_t start_us, end_us;
    const char *title; /* may be NULL */
} AeChapter;
int32_t ae_input_nb_chapters(const AeInput *in);
int ae_input_chapter(const AeInput *in, int32_t i, AeChapter *out);

/* Discard all packets of a stream (1) or keep them (0). */
void ae_input_set_discard(AeInput *in, int32_t stream, int32_t discard);
/* Reads the next packet into pkt (which is unreffed first). */
int ae_input_read(AeInput *in, AePacket *pkt);
/* Seek to the closest keyframe at or before ts_us (or after it if `forward`). */
int ae_input_seek(AeInput *in, int64_t ts_us, int32_t forward);
/* Reference the stream's attached picture (cover art) into pkt. */
int ae_input_attached_pic(const AeInput *in, int32_t stream, AePacket *pkt);
/* Matroska attachments (fonts). Returns 0 when not an attachment with data. */
int ae_input_attachment(const AeInput *in, int32_t stream, const char **filename,
                        const char **mimetype, const uint8_t **data, int32_t *len);

/* ---- packets ------------------------------------------------------------- */
AePacket *ae_packet_alloc(void);
void ae_packet_free(AePacket **pkt);
void ae_packet_unref(AePacket *pkt);
typedef struct AePacketInfo {
    int64_t pts, dts, duration, pos;
    int32_t stream_index, size, keyframe, corrupt;
    const uint8_t *data;
} AePacketInfo;
void ae_packet_info(const AePacket *pkt, AePacketInfo *out);

/* ---- decoding --------------------------------------------------------- */
typedef struct AeDecoderOptions {
    int32_t threads;        /* 0 = auto */
    int32_t hwaccel;        /* 0 = software only, 1 = try platform hardware */
    const char *hw_device;  /* specific device type ("vaapi"); NULL = platform default list */
    int32_t low_delay;
    int32_t skip_loop_filter; /* 1 = skip non-ref loop filter (fast decode) */
    const char *sub_charenc;  /* text subtitle input charset (e.g. "WINDOWS-1252"), NULL = UTF-8 */
} AeDecoderOptions;

/* An owned copy of a stream's codec parameters (+ time base), so decoders can
 * be (re)opened without access to the demuxer. */
int ae_codecpar_get(const AeInput *in, int32_t stream, AeCodecPar **out);
void ae_codecpar_free(AeCodecPar **p);
int ae_decoder_open_par(const AeCodecPar *par, const AeDecoderOptions *opts, AeDecoder **out);

int ae_decoder_open(const AeInput *in, int32_t stream, const AeDecoderOptions *opts,
                    AeDecoder **out);
void ae_decoder_close(AeDecoder **dec);
/* NULL when decoding in software. */
const char *ae_decoder_hw_name(const AeDecoder *dec);
const char *ae_decoder_name(const AeDecoder *dec);
void ae_decoder_dims(const AeDecoder *dec, int32_t *w, int32_t *h);
/* Subtitle header (ASS script info + styles) produced by text decoders. */
const uint8_t *ae_decoder_subtitle_header(const AeDecoder *dec, int32_t *len);
/* pkt may be NULL to start draining. */
int ae_decoder_send(AeDecoder *dec, const AePacket *pkt);
/* Hardware frames are transferred to system memory before returning. */
int ae_decoder_receive(AeDecoder *dec, AeFrame *frame);
void ae_decoder_flush(AeDecoder *dec);
/* Count of frames whose hardware download failed. */
int32_t ae_decoder_hw_failed(const AeDecoder *dec);

/* Subtitles: returns 1 if a subtitle was produced, 0 if not, <0 on error. */
int ae_decoder_decode_subtitle(AeDecoder *dec, const AePacket *pkt, AeSubtitle **out);
void ae_subtitle_free(AeSubtitle **sub);
enum { AE_SUB_BITMAP = 1, AE_SUB_TEXT = 2, AE_SUB_ASS = 3 };
typedef struct AeSubtitleInfo {
    int64_t pts_us;       /* AE_NOPTS if unknown */
    int64_t start_ms;     /* relative to pts */
    int64_t end_ms;       /* relative to pts; -1 if unknown */
    int32_t nb_rects;
} AeSubtitleInfo;
void ae_subtitle_info(const AeSubtitle *sub, AeSubtitleInfo *out);
typedef struct AeSubtitleRect {
    int32_t kind;
    int32_t x, y, w, h;
    int32_t nb_colors;
    int32_t linesize;
    const uint8_t *indices;  /* palette indices (bitmap), linesize stride */
    const uint32_t *palette; /* ARGB (native endian u32), nb_colors entries */
    const char *text;
    const char *ass;
} AeSubtitleRect;
int ae_subtitle_rect(const AeSubtitle *sub, int32_t i, AeSubtitleRect *out);

/* ---- frames ------------------------------------------------------------ */
enum {
    AE_PIX_OTHER = 0,
    AE_PIX_YUV420P = 1,
    AE_PIX_NV12 = 2,
    AE_PIX_YUV420P10 = 3,
    AE_PIX_P010 = 4,
    AE_PIX_RGBA = 5,
    AE_PIX_YUVJ420P = 6,
};
AeFrame *ae_frame_alloc(void);
void ae_frame_free(AeFrame **f);
void ae_frame_unref(AeFrame *f);
int ae_frame_ref(AeFrame *dst, const AeFrame *src);
typedef struct AeVideoFrameInfo {
    int32_t width, height;
    int32_t layout; /* AE_PIX_* */
    int32_t av_format;
    int32_t color_range, color_space, color_primaries, color_trc;
    int32_t sar_num, sar_den;
    int32_t interlaced, top_field_first, keyframe;
    int64_t pts;      /* best-effort timestamp, decoder time base; AE_NOPTS */
    int64_t duration; /* decoder time base, 0 if unknown */
    const uint8_t *data[4];
    int32_t linesize[4];
} AeVideoFrameInfo;
void ae_video_frame_info(const AeFrame *f, AeVideoFrameInfo *out);
/* Traits of an AVPixelFormat value: returns 0, or <0 for an unknown format. */
int ae_pix_fmt_traits(int32_t fmt, int32_t *is_rgb, int32_t *depth, int32_t *has_alpha);
typedef struct AeAudioFrameInfo {
    int64_t pts; /* decoder time base */
    int32_t nb_samples, sample_rate, channels;
} AeAudioFrameInfo;
void ae_audio_frame_info(const AeFrame *f, AeAudioFrameInfo *out);
/* Overwrite the frame's pts (used after filtering). */
void ae_frame_set_pts(AeFrame *f, int64_t pts);

/* Convert any video frame into `dst_layout` (AE_PIX_YUV420P / NV12 / RGBA /
 * P010) at dst_w x dst_h (0 = source size). `*cache` is created lazily and
 * must be released with ae_sws_free. */
int ae_video_convert(AeSws **cache, const AeFrame *src, int32_t dst_layout, int32_t dst_w,
                     int32_t dst_h, AeFrame *dst);
void ae_sws_free(AeSws **cache);

/* Encodes a video frame as a still image ("png" or "mjpeg") scaled to
 * dst_w x dst_h (0 = source size) and writes it to `path`. */
int ae_write_image(const AeFrame *src, const char *codec, int32_t dst_w, int32_t dst_h, const char *path);

/* ---- audio resampling: any decoded frame -> interleaved f32 ------------ */
int ae_resampler_new(int32_t out_rate, int32_t out_channels, AeResampler **out);
void ae_resampler_free(AeResampler **r);
/* Upper bound of output samples (per channel) for an input frame. */
int ae_resampler_out_capacity(AeResampler *r, const AeFrame *in);
/* Converts `in` (NULL = flush) into `out` (interleaved, capacity in samples
 * per channel). Returns samples per channel written. */
int ae_resampler_convert(AeResampler *r, const AeFrame *in, float *out, int32_t capacity);

/* ---- generic interleaved-f32 audio filter graph (e.g. "atempo=1.5") --------- */
int ae_afilter_new(int32_t rate, int32_t channels, const char *desc, AeAFilter **out);
void ae_afilter_free(AeAFilter **f);
int ae_afilter_push(AeAFilter *f, const float *data, int32_t nb_samples); /* data NULL = EOF */
/* Returns samples per channel written (0 = needs more input). */
int ae_afilter_pull(AeAFilter *f, float *out, int32_t capacity);

/* ---- generic video filter graph (e.g. "bwdif=mode=send_frame") ----------- */
int ae_vfilter_new(const AeFrame *first, int32_t tb_num, int32_t tb_den, const char *desc,
                   AeVFilter **out);
void ae_vfilter_free(AeVFilter **f);
int ae_vfilter_push(AeVFilter *f, AeFrame *frame); /* NULL = EOF; frame is consumed (unreffed) */
int ae_vfilter_pull(AeVFilter *f, AeFrame *out);    /* AVERROR(EAGAIN) when empty */

/* ---- libass ------------------------------------------------------------- */
int32_t ae_ass_available(void);
AeAss *ae_ass_new(void);
void ae_ass_free(AeAss **a);
typedef struct AeAssStyle {
    const char *font_name;   /* NULL/empty = keep */
    double font_size;        /* in script pixels at PlayResY 288 */
    uint32_t primary_rgba;   /* 0xRRGGBBAA, AA = 0xff opaque */
    uint32_t outline_rgba;
    uint32_t back_rgba;
    double outline;
    double shadow;
    int32_t bold;
    int32_t margin_v;
    int32_t border_style;    /* 1 outline+shadow, 3 opaque box */
} AeAssStyle;
/* Applies `style` to converted (non-ASS) tracks; native ASS keeps its own
 * styling unless force_all. font_scale scales all text. */
void ae_ass_configure(AeAss *a, const AeAssStyle *style, double font_scale, int32_t force_all,
                      double line_position /* 0..100, 0 = default bottom */);
AeAssTrack *ae_ass_track_new(AeAss *a, const uint8_t *header, int32_t header_len,
                             int32_t native_ass);
void ae_ass_track_free(AeAssTrack **t);
/* Event line in Matroska format: "ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text" */
void ae_ass_track_add(AeAssTrack *t, const char *line, int64_t start_ms, int64_t duration_ms);
void ae_ass_track_clear(AeAssTrack *t);
typedef struct AeAssImage {
    int32_t w, h, stride, dst_x, dst_y;
    uint32_t color; /* RRGGBBAA, AA = transparency (0 = opaque) */
    const uint8_t *bitmap;
} AeAssImage;
/* Renders the track at now_ms into a w x h canvas. Returns an iterator handle
 * (NULL = nothing visible). *changed: 0 identical to last call, 1 positions
 * changed, 2 content changed. */
const void *ae_ass_render(AeAss *a, AeAssTrack *t, int32_t w, int32_t h, int64_t now_ms,
                          int32_t *changed);
/* Fills *out from iterator `it` and returns the next iterator (or NULL). */
const void *ae_ass_image_next(const void *it, AeAssImage *out);
/* Adds an attached font (from a Matroska attachment). */
void ae_ass_add_font(AeAss *a, const char *name, const uint8_t *data, int32_t len);

#ifdef __cplusplus
}
#endif
#endif
