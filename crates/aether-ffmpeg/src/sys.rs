//! Raw declarations mirroring `shim/aether_shim.h`. Keep the two in sync:
//! every struct here is `#[repr(C)]` with the exact field order of the header.

#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_int, c_void};

macro_rules! opaque {
    ($($name:ident),*) => {$(
        #[repr(C)]
        pub struct $name {
            _p: [u8; 0],
        }
    )*};
}
opaque!(
    AePacket,
    AeFrame,
    AeInput,
    AeDecoder,
    AeSubtitle,
    AeSws,
    AeResampler,
    AeAFilter,
    AeVFilter,
    AeAss,
    AeAssTrack,
    AeCodecPar
);

pub const AE_NOPTS: i64 = i64::MIN;

pub const AE_KIND_VIDEO: i32 = 1;
pub const AE_KIND_AUDIO: i32 = 2;
pub const AE_KIND_SUBTITLE: i32 = 3;
pub const AE_KIND_ATTACHMENT: i32 = 4;
pub const AE_KIND_DATA: i32 = 5;

pub const AE_DISP_DEFAULT: i32 = 1 << 0;
pub const AE_DISP_FORCED: i32 = 1 << 1;
pub const AE_DISP_HEARING_IMPAIRED: i32 = 1 << 2;
pub const AE_DISP_VISUAL_IMPAIRED: i32 = 1 << 3;
pub const AE_DISP_ATTACHED_PIC: i32 = 1 << 4;
pub const AE_DISP_COMMENT: i32 = 1 << 5;

pub const AE_SUB_BITMAP: i32 = 1;
pub const AE_SUB_TEXT: i32 = 2;
pub const AE_SUB_ASS: i32 = 3;

pub const AE_PIX_OTHER: i32 = 0;
pub const AE_PIX_YUV420P: i32 = 1;
pub const AE_PIX_NV12: i32 = 2;
pub const AE_PIX_YUV420P10: i32 = 3;
pub const AE_PIX_P010: i32 = 4;
pub const AE_PIX_RGBA: i32 = 5;
pub const AE_PIX_YUVJ420P: i32 = 6;

pub type AeLogFn = unsafe extern "C" fn(level: c_int, line: *const c_char);

#[repr(C)]
pub struct AeCodecDesc {
    pub name: *const c_char,
    pub long_name: *const c_char,
    pub kind: i32,
    pub hw_capable: i32,
}

#[repr(C)]
pub struct AeDemuxerDesc {
    pub name: *const c_char,
    pub long_name: *const c_char,
    pub extensions: *const c_char,
}

#[repr(C)]
pub struct AeOpenOptions {
    pub interrupt_flag: *const i32,
    pub io_timeout_us: i64,
    pub reconnect: i32,
    pub user_agent: *const c_char,
    pub format_hint: *const c_char,
}

#[repr(C)]
pub struct AeStreamInfo {
    pub index: i32,
    pub kind: i32,
    pub codec_id: i32,
    pub tb_num: i32,
    pub tb_den: i32,
    pub start_time: i64,
    pub duration: i64,
    pub bit_rate: i64,
    pub nb_frames: i64,
    pub width: i32,
    pub height: i32,
    pub fr_num: i32,
    pub fr_den: i32,
    pub sar_num: i32,
    pub sar_den: i32,
    pub sample_rate: i32,
    pub channels: i32,
    pub disposition: i32,
    pub bits_per_raw_sample: i32,
    pub color_range: i32,
    pub color_space: i32,
    pub color_primaries: i32,
    pub color_trc: i32,
    pub rotation_deg: i32,
    pub subtitle_bitmap: i32,
    pub codec_name: [c_char; 32],
    pub codec_long_name: [c_char; 128],
    pub profile: [c_char; 48],
    pub pix_fmt: [c_char; 32],
    pub sample_fmt: [c_char; 16],
    pub channel_layout: [c_char; 64],
    pub language: [c_char; 16],
    pub title: [c_char; 256],
}

#[repr(C)]
pub struct AeChapter {
    pub start_us: i64,
    pub end_us: i64,
    pub title: *const c_char,
}

#[repr(C)]
pub struct AePacketInfo {
    pub pts: i64,
    pub dts: i64,
    pub duration: i64,
    pub pos: i64,
    pub stream_index: i32,
    pub size: i32,
    pub keyframe: i32,
    pub corrupt: i32,
    pub data: *const u8,
}

#[repr(C)]
pub struct AeDecoderOptions {
    pub threads: i32,
    pub hwaccel: i32,
    pub hw_device: *const c_char,
    pub low_delay: i32,
    pub skip_loop_filter: i32,
    pub sub_charenc: *const c_char,
}

#[repr(C)]
pub struct AeSubtitleInfo {
    pub pts_us: i64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub nb_rects: i32,
}

#[repr(C)]
pub struct AeSubtitleRect {
    pub kind: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub nb_colors: i32,
    pub linesize: i32,
    pub indices: *const u8,
    pub palette: *const u32,
    pub text: *const c_char,
    pub ass: *const c_char,
}

#[repr(C)]
pub struct AeVideoFrameInfo {
    pub width: i32,
    pub height: i32,
    pub layout: i32,
    pub av_format: i32,
    pub color_range: i32,
    pub color_space: i32,
    pub color_primaries: i32,
    pub color_trc: i32,
    pub sar_num: i32,
    pub sar_den: i32,
    pub interlaced: i32,
    pub top_field_first: i32,
    pub keyframe: i32,
    pub pts: i64,
    pub duration: i64,
    pub data: [*const u8; 4],
    pub linesize: [i32; 4],
}

#[repr(C)]
pub struct AeAudioFrameInfo {
    pub pts: i64,
    pub nb_samples: i32,
    pub sample_rate: i32,
    pub channels: i32,
}

#[repr(C)]
pub struct AeAssStyle {
    pub font_name: *const c_char,
    pub font_size: f64,
    pub primary_rgba: u32,
    pub outline_rgba: u32,
    pub back_rgba: u32,
    pub outline: f64,
    pub shadow: f64,
    pub bold: i32,
    pub margin_v: i32,
    pub border_style: i32,
}

#[repr(C)]
pub struct AeAssImage {
    pub w: i32,
    pub h: i32,
    pub stride: i32,
    pub dst_x: i32,
    pub dst_y: i32,
    pub color: u32,
    pub bitmap: *const u8,
}

// The FFmpeg libraries the shim calls. They are linked from an empty block:
// on Windows, `#[link]` on a block marks its functions as imported from a
// DLL, and the shim's own functions come from a static library.
#[link(name = "avformat")]
#[link(name = "avcodec")]
#[link(name = "avfilter")]
#[link(name = "avutil")]
#[link(name = "swscale")]
#[link(name = "swresample")]
unsafe extern "C" {}

// Implemented in shim/aether_shim.c, compiled into a static library by
// build.rs.
unsafe extern "C" {
    pub fn ae_err_eof() -> c_int;
    pub fn ae_err_eagain() -> c_int;
    pub fn ae_err_exit() -> c_int;
    pub fn ae_strerror(code: c_int, buf: *mut c_char, len: usize);
    pub fn ae_set_log(f: Option<AeLogFn>, max_level: c_int);
    pub fn ae_versions(buf: *mut c_char, len: usize);
    pub fn ae_ffmpeg_configuration() -> *const c_char;
    pub fn ae_ffmpeg_license() -> *const c_char;

    pub fn ae_next_decoder(state: *mut *mut c_void, out: *mut AeCodecDesc) -> c_int;
    pub fn ae_next_demuxer(state: *mut *mut c_void, out: *mut AeDemuxerDesc) -> c_int;
    pub fn ae_next_input_protocol(state: *mut *mut c_void) -> *const c_char;
    pub fn ae_next_hw_device_type(state: *mut c_int) -> *const c_char;

    pub fn ae_input_open(
        url: *const c_char,
        opts: *const AeOpenOptions,
        out: *mut *mut AeInput,
    ) -> c_int;
    pub fn ae_input_close(input: *mut *mut AeInput);
    pub fn ae_input_duration_us(input: *const AeInput) -> i64;
    pub fn ae_input_start_time_us(input: *const AeInput) -> i64;
    pub fn ae_input_bit_rate(input: *const AeInput) -> i64;
    pub fn ae_input_format_name(input: *const AeInput) -> *const c_char;
    pub fn ae_input_format_long_name(input: *const AeInput) -> *const c_char;
    pub fn ae_input_is_seekable(input: *const AeInput) -> i32;
    pub fn ae_input_nb_streams(input: *const AeInput) -> i32;
    pub fn ae_input_stream_info(input: *const AeInput, index: i32, out: *mut AeStreamInfo)
    -> c_int;
    pub fn ae_input_best_stream(input: *mut AeInput, kind: i32, related: i32) -> c_int;
    pub fn ae_input_metadata(
        input: *const AeInput,
        stream: i32,
        state: *mut i32,
        key: *mut *const c_char,
        value: *mut *const c_char,
    ) -> c_int;
    pub fn ae_input_nb_chapters(input: *const AeInput) -> i32;
    pub fn ae_input_chapter(input: *const AeInput, i: i32, out: *mut AeChapter) -> c_int;
    pub fn ae_input_set_discard(input: *mut AeInput, stream: i32, discard: i32);
    pub fn ae_input_read(input: *mut AeInput, pkt: *mut AePacket) -> c_int;
    pub fn ae_input_seek(input: *mut AeInput, ts_us: i64, forward: i32) -> c_int;
    pub fn ae_input_attached_pic(input: *const AeInput, stream: i32, pkt: *mut AePacket) -> c_int;
    pub fn ae_input_attachment(
        input: *const AeInput,
        stream: i32,
        filename: *mut *const c_char,
        mimetype: *mut *const c_char,
        data: *mut *const u8,
        len: *mut i32,
    ) -> c_int;

    pub fn ae_packet_alloc() -> *mut AePacket;
    pub fn ae_packet_free(pkt: *mut *mut AePacket);
    pub fn ae_packet_unref(pkt: *mut AePacket);
    pub fn ae_packet_info(pkt: *const AePacket, out: *mut AePacketInfo);

    pub fn ae_decoder_open(
        input: *const AeInput,
        stream: i32,
        opts: *const AeDecoderOptions,
        out: *mut *mut AeDecoder,
    ) -> c_int;
    pub fn ae_decoder_close(dec: *mut *mut AeDecoder);
    pub fn ae_codecpar_get(input: *const AeInput, stream: i32, out: *mut *mut AeCodecPar) -> c_int;
    pub fn ae_codecpar_free(p: *mut *mut AeCodecPar);
    pub fn ae_decoder_open_par(
        par: *const AeCodecPar,
        opts: *const AeDecoderOptions,
        out: *mut *mut AeDecoder,
    ) -> c_int;
    pub fn ae_write_image(
        src: *const AeFrame,
        codec: *const c_char,
        dst_w: i32,
        dst_h: i32,
        path: *const c_char,
    ) -> c_int;
    pub fn ae_decoder_hw_name(dec: *const AeDecoder) -> *const c_char;
    pub fn ae_decoder_name(dec: *const AeDecoder) -> *const c_char;
    pub fn ae_decoder_dims(dec: *const AeDecoder, w: *mut i32, h: *mut i32);
    pub fn ae_decoder_subtitle_header(dec: *const AeDecoder, len: *mut i32) -> *const u8;
    pub fn ae_decoder_send(dec: *mut AeDecoder, pkt: *const AePacket) -> c_int;
    pub fn ae_decoder_receive(dec: *mut AeDecoder, frame: *mut AeFrame) -> c_int;
    pub fn ae_decoder_flush(dec: *mut AeDecoder);
    pub fn ae_decoder_hw_failed(dec: *const AeDecoder) -> i32;
    pub fn ae_decoder_decode_subtitle(
        dec: *mut AeDecoder,
        pkt: *const AePacket,
        out: *mut *mut AeSubtitle,
    ) -> c_int;
    pub fn ae_subtitle_free(sub: *mut *mut AeSubtitle);
    pub fn ae_subtitle_info(sub: *const AeSubtitle, out: *mut AeSubtitleInfo);
    pub fn ae_subtitle_rect(sub: *const AeSubtitle, i: i32, out: *mut AeSubtitleRect) -> c_int;

    pub fn ae_frame_alloc() -> *mut AeFrame;
    pub fn ae_frame_free(f: *mut *mut AeFrame);
    pub fn ae_frame_unref(f: *mut AeFrame);
    pub fn ae_frame_ref(dst: *mut AeFrame, src: *const AeFrame) -> c_int;
    pub fn ae_video_frame_info(f: *const AeFrame, out: *mut AeVideoFrameInfo);
    pub fn ae_pix_fmt_traits(
        fmt: i32,
        is_rgb: *mut i32,
        depth: *mut i32,
        has_alpha: *mut i32,
    ) -> c_int;
    pub fn ae_audio_frame_info(f: *const AeFrame, out: *mut AeAudioFrameInfo);
    pub fn ae_frame_set_pts(f: *mut AeFrame, pts: i64);
    pub fn ae_video_convert(
        cache: *mut *mut AeSws,
        src: *const AeFrame,
        dst_layout: i32,
        dst_w: i32,
        dst_h: i32,
        dst: *mut AeFrame,
    ) -> c_int;
    pub fn ae_sws_free(cache: *mut *mut AeSws);

    pub fn ae_resampler_new(out_rate: i32, out_channels: i32, out: *mut *mut AeResampler) -> c_int;
    pub fn ae_resampler_free(r: *mut *mut AeResampler);
    pub fn ae_resampler_out_capacity(r: *mut AeResampler, input: *const AeFrame) -> c_int;
    pub fn ae_resampler_convert(
        r: *mut AeResampler,
        input: *const AeFrame,
        out: *mut f32,
        capacity: i32,
    ) -> c_int;

    pub fn ae_afilter_new(
        rate: i32,
        channels: i32,
        desc: *const c_char,
        out: *mut *mut AeAFilter,
    ) -> c_int;
    pub fn ae_afilter_free(f: *mut *mut AeAFilter);
    pub fn ae_afilter_push(f: *mut AeAFilter, data: *const f32, nb_samples: i32) -> c_int;
    pub fn ae_afilter_pull(f: *mut AeAFilter, out: *mut f32, capacity: i32) -> c_int;

    pub fn ae_vfilter_new(
        first: *const AeFrame,
        tb_num: i32,
        tb_den: i32,
        desc: *const c_char,
        out: *mut *mut AeVFilter,
    ) -> c_int;
    pub fn ae_vfilter_free(f: *mut *mut AeVFilter);
    pub fn ae_vfilter_push(f: *mut AeVFilter, frame: *mut AeFrame) -> c_int;
    pub fn ae_vfilter_pull(f: *mut AeVFilter, out: *mut AeFrame) -> c_int;

    pub fn ae_ass_available() -> i32;
    pub fn ae_ass_new() -> *mut AeAss;
    pub fn ae_ass_free(a: *mut *mut AeAss);
    pub fn ae_ass_configure(
        a: *mut AeAss,
        style: *const AeAssStyle,
        font_scale: f64,
        force_all: i32,
        line_pos: f64,
    );
    pub fn ae_ass_track_new(
        a: *mut AeAss,
        header: *const u8,
        header_len: i32,
        native: i32,
    ) -> *mut AeAssTrack;
    pub fn ae_ass_track_free(t: *mut *mut AeAssTrack);
    pub fn ae_ass_track_add(
        t: *mut AeAssTrack,
        line: *const c_char,
        start_ms: i64,
        duration_ms: i64,
    );
    pub fn ae_ass_track_clear(t: *mut AeAssTrack);
    pub fn ae_ass_render(
        a: *mut AeAss,
        t: *mut AeAssTrack,
        w: i32,
        h: i32,
        now_ms: i64,
        changed: *mut i32,
    ) -> *const c_void;
    pub fn ae_ass_image_next(it: *const c_void, out: *mut AeAssImage) -> *const c_void;
    pub fn ae_ass_add_font(a: *mut AeAss, name: *const c_char, data: *const u8, len: i32);
}

#[cfg(aether_libass)]
#[link(name = "ass")]
unsafe extern "C" {}
