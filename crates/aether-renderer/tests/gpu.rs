//! Renders decoded test pictures through the real shader on the local GPU
//! (any wgpu backend) and checks the read-back colours. Skips when no GPU
//! adapter is available (e.g. headless CI without a software rasteriser).

use aether_core::player::PictureSettings;
use aether_engine::VideoFrame;
use aether_ffmpeg::{
    Decoder, DecoderOptions, Frame, Input, MediaKind, OpenOptions, Packet, PixelLayout, Receive,
    VideoConverter,
};
use aether_renderer::{VideoResources, uniforms};
use eframe::egui_wgpu::wgpu;
use std::future::Future;
use std::path::PathBuf;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

fn block_on<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let adapter =
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
    eprintln!("adapter: {:?}", adapter.get_info());
    block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

fn decode_first(name: &str) -> Option<Frame> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/generated")
        .join(name);
    if !p.exists() {
        eprintln!("skipping: {name} missing (run scripts/gen-fixtures.sh)");
        return None;
    }
    let mut input = Input::open(&format!("file:{}", p.display()), &OpenOptions::default()).ok()?;
    let vs = input.best_stream(MediaKind::Video, None)?;
    let mut dec = Decoder::open(&input, vs, &DecoderOptions::default()).ok()?;
    let mut pkt = Packet::new().ok()?;
    let mut frame = Frame::new().ok()?;
    while input.read(&mut pkt).ok()? {
        if pkt.stream_index() == vs {
            let _ = dec.send(Some(&pkt));
            if dec.receive(&mut frame).ok()? == Receive::Frame {
                return Some(frame);
            }
        }
    }
    let _ = dec.send(None);
    (dec.receive(&mut frame).ok()? == Receive::Frame).then_some(frame)
}

fn convert(src: &Frame, layout: PixelLayout) -> Frame {
    let i = src.video_info();
    let mut dst = Frame::new().unwrap();
    VideoConverter::default()
        .convert(src, layout, i.width, i.height, &mut dst)
        .unwrap();
    assert_eq!(dst.video_info().layout, layout);
    dst
}

/// Renders `frame` into a `w`×`h` RGBA8 target and returns the pixels.
fn render(
    dev: &wgpu::Device,
    q: &wgpu::Queue,
    frame: &VideoFrame,
    pic: &PictureSettings,
    w: u32,
    h: u32,
) -> Vec<u8> {
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut res = VideoResources::new(dev, format);
    let u = uniforms(frame, pic, false);
    assert!(
        res.prepare(dev, q, frame, &u),
        "prepare failed for {:?}",
        frame.layout
    );
    let target = dev.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let bpr = (w * 4).next_multiple_of(256);
    let buf = dev.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (bpr * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = dev.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        res.draw(&mut pass);
    }
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    q.submit([enc.finish()]);
    buf.slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    dev.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let data = buf.slice(..).get_mapped_range().expect("mapped range");
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h {
        let s = (row * bpr) as usize;
        out.extend_from_slice(&data[s..s + (w * 4) as usize]);
    }
    out
}

fn px(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * w + x) * 4) as usize;
    [img[i], img[i + 1], img[i + 2]]
}

fn assert_color(got: [u8; 3], want: [u8; 3], what: &str) {
    let ok = got
        .iter()
        .zip(want)
        .all(|(g, w)| (*g as i32 - w as i32).abs() <= 6);
    assert!(ok, "{what}: got {got:?}, want {want:?}");
}

const STRIPES: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];

#[test]
fn renders_every_layout_with_correct_colours() {
    let Some((dev, q)) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let Some(f8) = decode_first("colors_420p.mkv") else {
        return;
    };
    let Some(f10) = decode_first("colors_420p10.mkv") else {
        return;
    };
    assert_eq!(f8.video_info().layout, PixelLayout::Yuv420p);
    assert_eq!(f10.video_info().layout, PixelLayout::Yuv420p10);
    let cases = vec![
        ("yuv420p", f8.try_clone().unwrap()),
        ("yuv420p10", f10.try_clone().unwrap()),
        ("nv12", convert(&f8, PixelLayout::Nv12)),
        ("p010", convert(&f10, PixelLayout::P010)),
        ("rgba", convert(&f8, PixelLayout::Rgba)),
    ];
    let pic = PictureSettings::default();
    for (i, (name, frame)) in cases.into_iter().enumerate() {
        let vf = VideoFrame::from_frame(frame, i as u64);
        let img = render(&dev, &q, &vf, &pic, 128, 64);
        for (s, want) in STRIPES.iter().enumerate() {
            // Sample the middle of each 32-px stripe, away from chroma edges.
            assert_color(
                px(&img, 128, s as u32 * 32 + 16, 32),
                *want,
                &format!("{name} stripe {s}"),
            );
        }
    }
}

#[test]
fn rotation_flip_and_adjustments() {
    let Some((dev, q)) = gpu() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let Some(f8) = decode_first("colors_420p.mkv") else {
        return;
    };
    let vf = VideoFrame::from_frame(f8, 1);
    // 90° clockwise: the left (red) stripe becomes the top band.
    let rot = PictureSettings {
        rotation: 90,
        ..Default::default()
    };
    let img = render(&dev, &q, &vf, &rot, 64, 128);
    assert_color(px(&img, 64, 32, 16), STRIPES[0], "rotated top");
    assert_color(px(&img, 64, 32, 112), STRIPES[3], "rotated bottom");
    // Horizontal flip: white on the left.
    let flip = PictureSettings {
        flip_h: true,
        ..Default::default()
    };
    let img = render(&dev, &q, &vf, &flip, 128, 64);
    assert_color(px(&img, 128, 16, 32), STRIPES[3], "flipped left");
    // Zero saturation turns red grey (Rec.709 luma of pure red ≈ 0.2126).
    let grey = PictureSettings {
        saturation: 0.0,
        ..Default::default()
    };
    let img = render(&dev, &q, &vf, &grey, 128, 64);
    let c = px(&img, 128, 16, 32);
    assert!(
        (c[0] as i32 - c[1] as i32).abs() <= 3 && (c[1] as i32 - c[2] as i32).abs() <= 3,
        "grey {c:?}"
    );
    assert!((45..=65).contains(&c[0]), "luma of red {c:?}");
    // Brightness +1 saturates everything to white.
    let bright = PictureSettings {
        brightness: 1.0,
        ..Default::default()
    };
    let img = render(&dev, &q, &vf, &bright, 128, 64);
    assert_color(px(&img, 128, 80, 32), [255, 255, 255], "bright blue");
}
