//! Integration tests against synthetic fixtures (run `scripts/gen-fixtures.sh`
//! first; tests skip with a message when fixtures are missing).

use aether_ffmpeg::*;
use std::path::PathBuf;

fn fixture(name: &str) -> Option<String> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/generated")
        .join(name);
    if p.exists() {
        Some(format!("file:{}", p.display()))
    } else {
        eprintln!("skipping: fixture {name} missing (run scripts/gen-fixtures.sh)");
        None
    }
}

fn decode_first_video_frames(url: &str, want: usize) -> Vec<(VideoFrameInfo, usize)> {
    let mut input = Input::open(url, &OpenOptions::default()).expect("open");
    let vs = input
        .best_stream(MediaKind::Video, None)
        .expect("video stream");
    let mut dec = Decoder::open(&input, vs, &DecoderOptions::default()).expect("decoder");
    let mut pkt = Packet::new().unwrap();
    let mut frame = Frame::new().unwrap();
    let mut out = Vec::new();
    while out.len() < want && input.read(&mut pkt).unwrap_or(false) {
        if pkt.stream_index() != vs {
            continue;
        }
        if dec.send(Some(&pkt)).is_err() {
            continue;
        }
        while let Ok(Receive::Frame) = dec.receive(&mut frame) {
            out.push((frame.video_info(), frame.planes().len()));
        }
    }
    out
}

#[test]
fn probes_streams_and_metadata() {
    let Some(url) = fixture("multi_audio.mkv") else {
        return;
    };
    let input = Input::open(&url, &OpenOptions::default()).unwrap();
    assert_eq!(input.format_name(), "matroska,webm");
    let streams = input.streams();
    assert_eq!(
        streams
            .iter()
            .filter(|s| s.kind == MediaKind::Audio)
            .count(),
        2
    );
    let fre = streams.iter().find(|s| s.language == "fre").unwrap();
    assert_eq!(fre.title, "Commentary");
    assert!(input.duration_us().unwrap() > 4_000_000);
    assert!(input.is_seekable());
}

#[test]
fn reads_chapters() {
    let Some(url) = fixture("chapters.mkv") else {
        return;
    };
    let input = Input::open(&url, &OpenOptions::default()).unwrap();
    let ch = input.chapters();
    assert_eq!(ch.len(), 3);
    assert_eq!(ch[1].title.as_deref(), Some("Middle"));
    assert_eq!(ch[1].start_us, 3_000_000);
}

#[test]
fn decodes_h264_into_native_planes() {
    let Some(url) = fixture("h264_aac.mp4") else {
        return;
    };
    let frames = decode_first_video_frames(&url, 5);
    assert_eq!(frames.len(), 5);
    let (info, planes) = frames[0];
    assert_eq!((info.width, info.height), (640, 360));
    assert_eq!(info.layout, PixelLayout::Yuv420p);
    assert_eq!(planes, 3);
    assert!(
        frames.windows(2).all(|w| w[1].0.pts > w[0].0.pts),
        "pts increase"
    );
}

#[test]
fn ten_bit_and_422_and_odd_sizes() {
    if let Some(url) = fixture("h264_10bit.mkv") {
        let f = decode_first_video_frames(&url, 1);
        assert_eq!(f[0].0.layout, PixelLayout::Yuv420p10);
    }
    if let Some(url) = fixture("yuv422.mov") {
        let f = decode_first_video_frames(&url, 1);
        assert_eq!(
            f[0].0.layout,
            PixelLayout::Other,
            "ProRes 4:2:2 needs conversion"
        );
        assert_eq!(f[0].1, 0);
    }
    if let Some(url) = fixture("odd_size.mkv") {
        let f = decode_first_video_frames(&url, 1);
        assert_eq!((f[0].0.width, f[0].0.height), (333, 201));
        assert_eq!(f[0].1, 3);
    }
}

#[test]
fn reports_rotation() {
    let Some(url) = fixture("rotated.mp4") else {
        return;
    };
    let mut input = Input::open(&url, &OpenOptions::default()).unwrap();
    let vs = input.best_stream(MediaKind::Video, None).unwrap();
    let r = input.stream(vs).unwrap().rotation_deg;
    // `-display_rotation 90` is counter-clockwise; we report the clockwise
    // rotation to apply for display (FFmpeg CLI autorotate convention).
    assert_eq!(r, 270, "rotation {r}");
}

#[test]
fn converts_other_layouts_and_writes_png() {
    let Some(url) = fixture("yuv422.mov") else {
        return;
    };
    let mut input = Input::open(&url, &OpenOptions::default()).unwrap();
    let vs = input.best_stream(MediaKind::Video, None).unwrap();
    let mut dec = Decoder::open(&input, vs, &DecoderOptions::default()).unwrap();
    let mut pkt = Packet::new().unwrap();
    let mut frame = Frame::new().unwrap();
    'outer: while input.read(&mut pkt).unwrap() {
        if pkt.stream_index() == vs {
            dec.send(Some(&pkt)).unwrap();
            if dec.receive(&mut frame).unwrap() == Receive::Frame {
                break 'outer;
            }
        }
    }
    let mut conv = VideoConverter::default();
    let mut out = Frame::new().unwrap();
    conv.convert(&frame, PixelLayout::Yuv420p, 0, 0, &mut out)
        .unwrap();
    assert_eq!(out.video_info().layout, PixelLayout::Yuv420p);
    assert_eq!(out.planes().len(), 3);
    conv.convert(&frame, PixelLayout::Rgba, 160, 90, &mut out)
        .unwrap();
    assert_eq!(out.planes()[0].rows, 90);

    let png = std::env::temp_dir().join(format!("aether-shot-{}.png", std::process::id()));
    frame.write_image(ImageFormat::Png, 320, 180, &png).unwrap();
    let bytes = std::fs::read(&png).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    std::fs::remove_file(&png).unwrap();
    let jpg = std::env::temp_dir().join(format!("aether-shot-{}.jpg", std::process::id()));
    frame.write_image(ImageFormat::Jpeg, 0, 0, &jpg).unwrap();
    assert_eq!(&std::fs::read(&jpg).unwrap()[..2], b"\xff\xd8");
    std::fs::remove_file(&jpg).unwrap();
}

#[test]
fn decodes_and_resamples_audio_and_applies_tempo() {
    let Some(url) = fixture("tone_51.flac") else {
        return;
    };
    let mut input = Input::open(&url, &OpenOptions::default()).unwrap();
    let a = input.best_stream(MediaKind::Audio, None).unwrap();
    assert_eq!(input.stream(a).unwrap().channels, 6);
    let mut dec = Decoder::open(&input, a, &DecoderOptions::default()).unwrap();
    let mut rs = Resampler::new(44_100, 2).unwrap();
    let mut pkt = Packet::new().unwrap();
    let mut frame = Frame::new().unwrap();
    let mut pcm = Vec::new();
    while input.read(&mut pkt).unwrap() {
        dec.send(Some(&pkt)).unwrap();
        while dec.receive(&mut frame).unwrap() == Receive::Frame {
            rs.convert(Some(&frame), &mut pcm).unwrap();
        }
    }
    dec.send(None).unwrap();
    while dec.receive(&mut frame).unwrap() == Receive::Frame {
        rs.convert(Some(&frame), &mut pcm).unwrap();
    }
    rs.convert(None, &mut pcm).unwrap();
    let secs = pcm.len() as f64 / 2.0 / 44_100.0;
    assert!(
        (secs - 3.0).abs() < 0.05,
        "duration after resampling: {secs}"
    );
    assert!(pcm.iter().any(|s| s.abs() > 0.1), "downmix is not silent");

    let mut tempo = AudioFilter::new(44_100, 2, "atempo=2.0").unwrap();
    let mut fast = Vec::new();
    for chunk in pcm.chunks(4096) {
        tempo.push(chunk).unwrap();
        tempo.pull(&mut fast).unwrap();
    }
    tempo.push(&[]).unwrap();
    tempo.pull(&mut fast).unwrap();
    let fast_secs = fast.len() as f64 / 2.0 / 44_100.0;
    assert!(
        (fast_secs - 1.5).abs() < 0.1,
        "atempo=2 halves duration: {fast_secs}"
    );
}

#[test]
fn decodes_embedded_text_subtitles_and_renders_with_libass() {
    let Some(url) = fixture("with_subs.mkv") else {
        return;
    };
    let mut input = Input::open(&url, &OpenOptions::default()).unwrap();
    let subs: Vec<_> = input
        .streams()
        .into_iter()
        .filter(|s| s.kind == MediaKind::Subtitle)
        .collect();
    assert_eq!(subs.len(), 2);
    let srt = subs
        .iter()
        .find(|s| s.codec_name == "subrip")
        .unwrap()
        .index;
    let mut dec = Decoder::open(&input, srt, &DecoderOptions::default()).unwrap();
    let header = dec.subtitle_header();
    assert!(String::from_utf8_lossy(&header).contains("[Script Info]"));
    let mut pkt = Packet::new().unwrap();
    let mut lines = Vec::new();
    while input.read(&mut pkt).unwrap() {
        if pkt.stream_index() != srt {
            continue;
        }
        if let Some(sub) = dec.decode_subtitle(Some(&pkt)).unwrap() {
            let info = sub.info();
            for r in sub.rects() {
                if let SubtitleRect::Ass(line) = r {
                    lines.push((
                        line,
                        info.pts_us.unwrap() / 1000 + info.start_ms,
                        info.end_ms.unwrap(),
                    ));
                }
            }
        }
    }
    assert_eq!(lines.len(), 3);
    assert!(lines[0].0.contains("Hello from"));
    assert!(lines[2].0.contains("字幕"));

    if !libass_available() {
        eprintln!("libass unavailable; skipping render check");
        return;
    }
    let mut ass = AssRenderer::new().unwrap();
    let mut track = ass.new_track(&header, false).unwrap();
    for (l, start, dur) in &lines {
        track.add_event(l, *start, *dur);
    }
    let mut count = 0;
    ass.render(&mut track, 640, 360, 1000, |img| {
        assert!(img.w > 0 && img.alpha.len() >= img.stride * img.h as usize);
        count += 1;
    });
    assert!(count > 0, "subtitle visible at 1 s");
    let mut count = 0;
    ass.render(&mut track, 640, 360, 2_800, |_| count += 1);
    assert_eq!(count, 0, "gap between events");
}

#[test]
fn damaged_inputs_fail_gracefully() {
    if let Some(url) = fixture("garbage.mp4") {
        assert!(Input::open(&url, &OpenOptions::default()).is_err());
    }
    if let Some(url) = fixture("truncated.mp4") {
        // A truncated MP4 may or may not open (moov placement); it must not crash.
        if let Ok(mut input) = Input::open(&url, &OpenOptions::default()) {
            let mut pkt = Packet::new().unwrap();
            while let Ok(true) = input.read(&mut pkt) {}
        }
    }
    if let Some(url) = fixture("corrupted.mkv") {
        let frames = decode_first_video_frames(&url, 1000);
        assert!(!frames.is_empty(), "decoder recovers past corruption");
    }
}

#[test]
fn interrupt_aborts_open() {
    let Some(url) = fixture("h264_aac.mp4") else {
        return;
    };
    let int = Interrupt::new();
    int.trigger();
    let r = Input::open(
        &url,
        &OpenOptions {
            interrupt: Some(int),
            ..Default::default()
        },
    );
    assert!(r.is_err_and(|e| e.is_interrupted()));
}
