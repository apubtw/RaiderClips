use std::collections::VecDeque;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

pub const SECOND: i64 = 10_000_000;
pub const AUDIO_RATE: i64 = 48_000;
pub const AUDIO_BLOCK: i64 = 4; // stereo 16-bit

#[derive(Clone)]
pub struct Packet {
    pub pts: i64,
    pub key: bool,
    pub data: Arc<[u8]>,
}

#[derive(Clone)]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub header: Vec<u8>,
}

#[derive(Clone)]
pub struct Snapshot {
    pub format: VideoFormat,
    pub video: Vec<Packet>,
    pub audio: Vec<Packet>,
}

pub enum Event {
    Format(VideoFormat),
    Video(Packet),
    Audio(Packet),
}

pub struct Buffer {
    keep: i64,
    format: Option<VideoFormat>,
    video: VecDeque<Packet>,
    audio: VecDeque<Packet>,
    recorder: Option<Sender<Event>>,
}

pub type Shared = Arc<Mutex<Buffer>>;

impl Buffer {
    pub fn new(seconds: u32) -> Self {
        Self {
            keep: seconds as i64 * SECOND,
            format: None,
            video: VecDeque::new(),
            audio: VecDeque::new(),
            recorder: None,
        }
    }

    pub fn set_keep(&mut self, seconds: u32) {
        self.keep = seconds as i64 * SECOND;
    }

    pub fn set_format(&mut self, format: VideoFormat) {
        self.video.clear();
        self.send(Event::Format(format.clone()));
        self.format = Some(format);
    }

    pub fn start_recording(&mut self, sender: Sender<Event>) {
        self.recorder = Some(sender);
        if let Some(format) = self.format.clone() {
            self.send(Event::Format(format));
        }
    }

    pub fn stop_recording(&mut self) {
        self.recorder = None;
    }

    fn send(&self, event: Event) {
        if let Some(recorder) = &self.recorder {
            let _ = recorder.send(event);
        }
    }

    pub fn push_video(&mut self, packet: Packet) {
        self.send(Event::Video(packet.clone()));
        let key = packet.key;
        let oldest = packet.pts - self.keep;
        self.video.push_back(packet);
        if !key {
            return;
        }
        while let Some(next) = self.video.iter().skip(1).position(|p| p.key) {
            if self.video[next + 1].pts > oldest {
                break;
            }
            self.video.drain(..=next);
        }
    }

    pub fn push_audio(&mut self, packet: Packet) {
        self.send(Event::Audio(packet.clone()));
        let oldest = self
            .video
            .front()
            .map(|v| v.pts)
            .unwrap_or(packet.pts - self.keep)
            - SECOND;
        self.audio.push_back(packet);
        while self.audio.front().is_some_and(|a| a.pts < oldest) {
            self.audio.pop_front();
        }
    }

    pub fn snapshot(&self) -> Option<Snapshot> {
        if self.video.is_empty() {
            return None;
        }
        Some(Snapshot {
            format: self.format.clone()?,
            video: self.video.iter().cloned().collect(),
            audio: self.audio.iter().cloned().collect(),
        })
    }
}
