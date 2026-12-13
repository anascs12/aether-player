//! The demux thread: reads packets, routes them to the decoder queues,
//! decodes the selected subtitle stream inline (subtitle decoding is cheap,
//! and it keeps subtitle events in step with the read position), performs
//! seeks, and interleaves an external audio file by timestamp.

use crate::queue::{QItem, lock};
use crate::session::{PendingInput, Shared};
use crate::subs::events_from;
use aether_core::player::TrackId;
use aether_ffmpeg::{Decoder, DecoderOptions, Input, Packet, Rational};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Packets per queue before the demuxer may pause (ffplay's MIN_FRAMES).
const MIN_PACKETS: usize = 25;
/// Buffered duration per queue for local files.
const LOCAL_BUFFER_US: i64 = 1_000_000;
/// Give up on an input after this many consecutive read errors.
const MAX_READ_ERRORS: u32 = 64;

struct SubDecoder {
    stream: usize,
    dec: Decoder,
    canvas: (u32, u32),
}

struct ExtInput {
    p: PendingInput,
    pkt: Packet,
    last_us: i64,
    eof: bool,
}

fn take_packet(pkt: &mut Packet) -> Option<Packet> {
    Packet::new()
        .ok()
        .map(|fresh| std::mem::replace(pkt, fresh))
}

fn queue_full(level: crate::queue::QueueLevel, target_us: i64) -> bool {
    level.has_eof
        || (level.packets >= MIN_PACKETS && level.duration_us >= target_us)
        || level.packets >= 4000
}

pub(crate) fn run(sh: Arc<Shared>, mut input: Input) {
    let Ok(mut pkt) = Packet::new() else {
        sh.events.emit(aether_core::player::Event::Error(
            "Out of memory while starting playback.".into(),
        ));
        return;
    };
    let mut serial = sh.serial();
    let mut main_eof = false;
    let mut main_last_us = i64::MIN;
    let mut errors = 0u32;
    let mut routing_seen = 0u64;
    let mut audio_target: Option<TrackId> = None;
    let mut sub: Option<SubDecoder> = None;
    let mut exts: Vec<ExtInput> = Vec::new();
    let target_us = LOCAL_BUFFER_US.max(sh.caching_us);
    let video_size = sh
        .video_stream
        .map_or((1280, 720), |i| (sh.streams[i].width, sh.streams[i].height));

    while !sh.aborted() {
        for p in lock(&sh.pending_inputs).drain(..) {
            match Packet::new() {
                Ok(pkt) => exts.push(ExtInput {
                    p,
                    pkt,
                    last_us: i64::MIN,
                    eof: false,
                }),
                Err(_) => tracing::warn!("cannot allocate a packet for an external track"),
            }
        }

        if let Some(req) = lock(&sh.seek).take() {
            let ts = req.target.as_micros() + sh.start_us;
            if let Err(e) = input.seek(ts, false) {
                if e.is_interrupted() {
                    break;
                }
                sh.warn(format!("Seeking failed: {e}"));
            }
            for x in &mut exts {
                if let Err(e) = x.p.input.seek(req.target.as_micros() + x.p.start_us, false) {
                    tracing::warn!("external track seek failed: {e}");
                }
                x.eof = false;
                x.last_us = i64::MIN;
            }
            if let Some(s) = sub.as_mut() {
                s.dec.flush();
            }
            serial = req.serial;
            main_eof = false;
            main_last_us = req.target.as_micros();
            errors = 0;
            sh.demux_eof.store(false, Ordering::Release);
            continue;
        }

        let cur_gen = sh.routing_gen.load(Ordering::Acquire);
        if cur_gen != routing_seen {
            routing_seen = cur_gen;
            audio_target = *lock(&sh.audio_sel);
            let want_sub = *lock(&sh.sub_sel);
            for s in &sh.streams {
                let keep = Some(s.index) == sh.video_stream
                    || audio_target == Some(TrackId::Embedded(s.index))
                    || want_sub == Some(TrackId::Embedded(s.index));
                input.set_discard(s.index, !keep);
            }
            match want_sub {
                Some(TrackId::Embedded(i)) if sub.as_ref().is_none_or(|s| s.stream != i) => {
                    sub = open_sub_decoder(&sh, i, video_size);
                }
                Some(TrackId::Embedded(_)) => {}
                _ => sub = None,
            }
        }

        let ext_idx = match audio_target {
            Some(id @ TrackId::External(_)) => exts.iter().position(|x| x.p.id == id),
            _ => None,
        };
        let ext_done = ext_idx.is_none_or(|i| exts[i].eof);
        if main_eof && ext_done {
            if !sh.demux_eof.swap(true, Ordering::AcqRel) {
                tracing::debug!("demuxer reached the end");
            }
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        // Backpressure: wait while every active queue is comfortably full.
        let (lv, la) = (sh.video_q.level(), sh.audio_q.level());
        let over_bytes = lv.bytes + la.bytes > sh.max_queue_bytes;
        let v_ok = sh.video_stream.is_none() || queue_full(lv, target_us);
        let a_ok = audio_target.is_none() || queue_full(la, target_us);
        if over_bytes || (v_ok && a_ok) {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }

        if let Some(i) = ext_idx
            && !exts[i].eof
            && (main_eof || exts[i].last_us <= main_last_us)
        {
            read_external(&sh, &mut exts[i], serial);
            continue;
        }
        if main_eof {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }

        match input.read(&mut pkt) {
            Ok(true) => {
                errors = 0;
                let si = pkt.stream_index();
                let Some(st) = sh.streams.get(si) else {
                    pkt.unref();
                    continue; // a stream appeared after probing (e.g. MPEG-TS); ignore it
                };
                let info = pkt.info();
                let tb = st.time_base;
                if let Some(ts) = info.dts.or(info.pts) {
                    main_last_us = tb.to_us(ts) - sh.start_us;
                }
                let dur = tb.to_us(info.duration);
                if Some(si) == sh.video_stream {
                    if let Some(p) = take_packet(&mut pkt) {
                        sh.video_q.push(
                            QItem::Packet {
                                pkt: p,
                                serial,
                                source: TrackId::Embedded(si),
                            },
                            dur,
                        );
                    }
                } else if audio_target == Some(TrackId::Embedded(si)) {
                    if let Some(p) = take_packet(&mut pkt) {
                        sh.audio_q.push(
                            QItem::Packet {
                                pkt: p,
                                serial,
                                source: TrackId::Embedded(si),
                            },
                            dur,
                        );
                    }
                } else if let Some(s) = sub.as_mut().filter(|s| s.stream == si) {
                    decode_sub(&sh, s, &pkt, tb);
                    pkt.unref();
                } else {
                    pkt.unref();
                }
            }
            Ok(false) => {
                main_eof = true;
                if sh.video_stream.is_some() {
                    sh.video_q.push(QItem::Eof { serial }, 0);
                }
                if matches!(audio_target, Some(TrackId::Embedded(_))) {
                    sh.audio_q.push(QItem::Eof { serial }, 0);
                }
            }
            Err(e) if e.is_interrupted() || sh.aborted() => break,
            Err(e) if e.is_again() => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                errors += 1;
                tracing::debug!("read error {errors}: {e}");
                if errors >= MAX_READ_ERRORS {
                    sh.warn(format!("Stopped reading after repeated errors: {e}"));
                    main_eof = true;
                    if sh.video_stream.is_some() {
                        sh.video_q.push(QItem::Eof { serial }, 0);
                    }
                    if matches!(audio_target, Some(TrackId::Embedded(_))) {
                        sh.audio_q.push(QItem::Eof { serial }, 0);
                    }
                }
            }
        }
    }
}

fn read_external(sh: &Shared, x: &mut ExtInput, serial: u64) {
    match x.p.input.read(&mut x.pkt) {
        Ok(true) => {
            if x.pkt.stream_index() != x.p.stream {
                x.pkt.unref();
                return;
            }
            let info = x.pkt.info();
            if let Some(ts) = info.dts.or(info.pts) {
                x.last_us = x.p.time_base.to_us(ts) - x.p.start_us;
            }
            let dur = x.p.time_base.to_us(info.duration);
            if let Some(p) = take_packet(&mut x.pkt) {
                sh.audio_q.push(
                    QItem::Packet {
                        pkt: p,
                        serial,
                        source: x.p.id,
                    },
                    dur,
                );
            }
        }
        Ok(false) => {
            x.eof = true;
            sh.audio_q.push(QItem::Eof { serial }, 0);
        }
        Err(e) if e.is_again() => {}
        Err(e) => {
            tracing::warn!("external audio read failed: {e}");
            x.eof = true;
            sh.audio_q.push(QItem::Eof { serial }, 0);
        }
    }
}

fn open_sub_decoder(sh: &Shared, stream: usize, video_size: (u32, u32)) -> Option<SubDecoder> {
    let params = sh.params.get(stream)?.as_ref()?;
    match Decoder::open_params(params, &DecoderOptions::default()) {
        Ok(dec) => {
            let header = dec.subtitle_header();
            let native = matches!(sh.streams[stream].codec_name.as_str(), "ass" | "ssa");
            let canvas = match dec.dims() {
                (w, h) if w > 0 && h > 0 => (w, h),
                _ => video_size,
            };
            lock(&sh.subs).select(Some(TrackId::Embedded(stream)), &header, native);
            Some(SubDecoder {
                stream,
                dec,
                canvas,
            })
        }
        Err(e) => {
            sh.warn(format!("Cannot decode this subtitle track: {e}"));
            None
        }
    }
}

fn decode_sub(sh: &Shared, s: &mut SubDecoder, pkt: &Packet, tb: Rational) {
    let info = pkt.info();
    let pts = info.pts.map(|p| tb.to_us(p));
    match s.dec.decode_subtitle(Some(pkt)) {
        Ok(Some(sub)) => {
            let mut st = lock(&sh.subs);
            if st.active() != Some(TrackId::Embedded(s.stream)) {
                return;
            }
            for ev in events_from(&sub, pts, tb.to_us(info.duration), sh.start_us, s.canvas) {
                st.add(ev);
            }
        }
        Ok(None) => {}
        Err(e) => tracing::debug!("subtitle decode error: {e}"),
    }
}
