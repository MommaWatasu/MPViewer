use anyhow::Result;
use openh264::formats::YUVSource;
use crossbeam_channel::{bounded, Receiver, Sender};
use std::io::Cursor;
use std::thread;
use std::time::{Duration, Instant};

pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    /// Interleaved RGBA bytes
    pub rgba: Vec<u8>,
    pub pts_secs: f64,
}

pub enum DecoderCommand {
    Play,
    Pause,
    Seek(f64),
    Stop,
}

pub enum DecoderMessage {
    Frame(VideoFrame),
    Duration(f64),
    EndOfStream,
    Error(String),
}

pub struct DecoderThread {
    pub cmd_tx: Sender<DecoderCommand>,
    pub frame_rx: Receiver<DecoderMessage>,
    pub handle: thread::JoinHandle<()>,
}

pub fn spawn(mp4_bytes: Vec<u8>) -> DecoderThread {
    let (cmd_tx, cmd_rx) = bounded::<DecoderCommand>(32);
    let (frame_tx, frame_rx) = bounded::<DecoderMessage>(4);

    let handle = thread::spawn(move || {
        if let Err(e) = decode_loop(mp4_bytes, cmd_rx, frame_tx.clone()) {
            let _ = frame_tx.send(DecoderMessage::Error(e.to_string()));
        }
    });

    DecoderThread {
        cmd_tx,
        frame_rx,
        handle,
    }
}

fn decode_loop(
    mp4_bytes: Vec<u8>,
    cmd_rx: Receiver<DecoderCommand>,
    frame_tx: Sender<DecoderMessage>,
) -> Result<()> {
    let size = mp4_bytes.len() as u64;
    let cursor = Cursor::new(mp4_bytes);
    let mut mp4 = mp4::Mp4Reader::read_header(cursor, size)?;

    // Find video track (H.264 / AVC)
    let video_track_id = mp4
        .tracks()
        .iter()
        .find(|(_, t)| matches!(t.media_type(), Ok(mp4::MediaType::H264)))
        .map(|(id, _)| *id);

    let track_id = match video_track_id {
        Some(id) => id,
        None => mp4
            .tracks()
            .iter()
            .find(|(_, t)| t.track_type().ok() == Some(mp4::TrackType::Video))
            .map(|(id, _)| *id)
            .ok_or_else(|| anyhow::anyhow!("No video track found in MP4"))?,
    };

    let timescale = mp4.tracks().get(&track_id).unwrap().timescale();
    let duration_secs = mp4
        .tracks()
        .get(&track_id)
        .unwrap()
        .duration()
        .as_secs_f64();
    let sample_count = mp4.tracks().get(&track_id).unwrap().sample_count();

    let _ = frame_tx.send(DecoderMessage::Duration(duration_secs));

    let mut decoder = openh264::decoder::Decoder::new()?;

    // Wait for Play command before starting
    loop {
        match cmd_rx.recv() {
            Ok(DecoderCommand::Play) => break,
            Ok(DecoderCommand::Stop) | Err(_) => return Ok(()),
            _ => {}
        }
    }

    let mut paused = false;
    let mut wall_start = Instant::now();
    let mut seek_offset = 0.0f64;
    let mut sample_id = 1u32;

    while sample_id <= sample_count {
        // Handle commands (non-blocking during playback, blocking when paused)
        loop {
            let cmd = if paused {
                cmd_rx.recv().ok()
            } else {
                cmd_rx.try_recv().ok()
            };

            match cmd {
                None if paused => return Ok(()),
                None => break,
                Some(DecoderCommand::Play) => {
                    if paused {
                        paused = false;
                        wall_start = Instant::now();
                        seek_offset = 0.0;
                    }
                    break;
                }
                Some(DecoderCommand::Pause) => {
                    paused = true;
                    continue;
                }
                Some(DecoderCommand::Stop) => return Ok(()),
                Some(DecoderCommand::Seek(t)) => {
                    sample_id =
                        time_to_sample_id(&mut mp4, track_id, t, sample_count, timescale);
                    wall_start = Instant::now();
                    seek_offset = t;
                    decoder = openh264::decoder::Decoder::new()?;
                    paused = false;
                    break;
                }
            }
        }

        if paused {
            continue;
        }

        let sample = match mp4.read_sample(track_id, sample_id)? {
            Some(s) => s,
            None => break,
        };

        let pts_secs = sample.start_time as f64 / timescale as f64;

        let annexb = avcc_to_annexb(&sample.bytes);
        let yuv_frame = match decoder.decode(&annexb) {
            Ok(Some(f)) => f,
            Ok(None) => {
                sample_id += 1;
                continue;
            }
            Err(e) => {
                log::warn!("Decode error at sample {}: {}", sample_id, e);
                sample_id += 1;
                continue;
            }
        };

        let (width, height) = yuv_frame.dimensions();
        let mut rgba = vec![0u8; width * height * 4];
        yuv_frame.write_rgba8(&mut rgba);

        // PTS-based timing: sleep until this frame should be displayed
        let elapsed = wall_start.elapsed().as_secs_f64();
        let target = pts_secs - seek_offset;
        if target > elapsed {
            thread::sleep(Duration::from_secs_f64(target - elapsed));
        }

        if frame_tx
            .send(DecoderMessage::Frame(VideoFrame {
                width: width as u32,
                height: height as u32,
                rgba,
                pts_secs,
            }))
            .is_err()
        {
            return Ok(());
        }

        sample_id += 1;
    }

    let _ = frame_tx.send(DecoderMessage::EndOfStream);
    Ok(())
}

fn time_to_sample_id(
    mp4: &mut mp4::Mp4Reader<Cursor<Vec<u8>>>,
    track_id: u32,
    target_secs: f64,
    sample_count: u32,
    timescale: u32,
) -> u32 {
    let target_ticks = (target_secs * timescale as f64) as u64;
    let mut best = 1u32;
    for id in 1..=sample_count {
        if let Ok(Some(s)) = mp4.read_sample(track_id, id) {
            if s.start_time <= target_ticks {
                best = id;
            } else {
                break;
            }
        }
    }
    best
}

/// Convert AVCC-framed H.264 NAL units to Annex-B format.
fn avcc_to_annexb(avcc: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(avcc.len() + 4);
    let mut pos = 0;
    while pos + 4 <= avcc.len() {
        let nal_len =
            u32::from_be_bytes([avcc[pos], avcc[pos + 1], avcc[pos + 2], avcc[pos + 3]]) as usize;
        pos += 4;
        if pos + nal_len > avcc.len() {
            break;
        }
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        out.extend_from_slice(&avcc[pos..pos + nal_len]);
        pos += nal_len;
    }
    out
}
