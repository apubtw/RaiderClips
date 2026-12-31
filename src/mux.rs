use crate::buffer::{AUDIO_BLOCK, AUDIO_RATE, Event, Packet, SECOND, Snapshot, VideoFormat};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::{HSTRING, Result};

pub fn pack(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | low as u64
}

pub fn set_video_attributes(media: &IMFMediaType, width: u32, height: u32, fps: u32) -> Result<()> {
    unsafe {
        media.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
        media.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        media.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        media.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        media.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        media.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        media.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        media.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
    }
}

pub fn sample(time: i64, duration: i64, key: bool, data: &[u8]) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut dest = std::ptr::null_mut();
        buffer.Lock(&mut dest, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), dest, data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(data.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(duration)?;
        if key {
            sample.SetUINT32(&MFSampleExtension_CleanPoint, 1)?;
        }
        Ok(sample)
    }
}

pub fn new_clip_path(folder: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let t = unsafe { GetLocalTime() };
    let name = format!(
        "Clip {:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let mut path = folder.join(format!("{name}.mp4"));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{name} ({n}).mp4"));
        n += 1;
    }
    Ok(path)
}

pub fn save_replay(folder: &Path, snapshot: Snapshot) -> std::result::Result<PathBuf, String> {
    let path = new_clip_path(folder).map_err(|e| e.to_string())?;
    write_snapshot(&path, &snapshot).map_err(|e| e.message().to_string())?;
    Ok(path)
}

fn write_snapshot(path: &Path, snapshot: &Snapshot) -> Result<()> {
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.unwrap();
        attributes.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &attributes)?;

        let video_type = MFCreateMediaType()?;
        set_video_attributes(
            &video_type,
            snapshot.format.width,
            snapshot.format.height,
            snapshot.format.fps,
        )?;
        video_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        video_type.SetUINT32(&MF_MT_AVG_BITRATE, snapshot.format.bitrate)?;
        if !snapshot.format.header.is_empty() {
            video_type.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &snapshot.format.header)?;
        }
        let video = writer.AddStream(&video_type)?;
        writer.SetInputMediaType(video, &video_type, None)?;

        let audio = add_aac(&writer)?;
        writer.BeginWriting()?;

        let frame = SECOND / snapshot.format.fps.max(1) as i64;
        let mut base = None;
        let mut audio_iter = snapshot.audio.iter().peekable();
        for packet in &snapshot.video {
            if base.is_none() && !packet.key {
                continue;
            }
            let start = *base.get_or_insert(packet.pts);
            writer.WriteSample(
                video,
                &sample(packet.pts - start, frame, packet.key, &packet.data)?,
            )?;
            while let Some(sound) = audio_iter.next_if(|a| a.pts <= packet.pts) {
                write_pcm(&writer, audio, start, sound)?;
            }
        }
        writer.Finalize()
    }
}

unsafe fn add_aac(writer: &IMFSinkWriter) -> Result<u32> {
    unsafe {
        let aac = MFCreateMediaType()?;
        aac.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        aac.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        aac.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        aac.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_RATE as u32)?;
        aac.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
        let track = writer.AddStream(&aac)?;
        let pcm = MFCreateMediaType()?;
        pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        pcm.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_RATE as u32)?;
        pcm.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, AUDIO_BLOCK as u32)?;
        pcm.SetUINT32(
            &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
            (AUDIO_RATE * AUDIO_BLOCK) as u32,
        )?;
        writer.SetInputMediaType(track, &pcm, None)?;
        Ok(track)
    }
}

fn write_pcm(writer: &IMFSinkWriter, track: u32, base: i64, packet: &Packet) -> Result<()> {
    let early = ((base - packet.pts).max(0) * AUDIO_RATE / SECOND * AUDIO_BLOCK) as usize;
    if early >= packet.data.len() {
        return Ok(());
    }
    let data = &packet.data[early..];
    let duration = data.len() as i64 / AUDIO_BLOCK * SECOND / AUDIO_RATE;
    unsafe { writer.WriteSample(track, &sample((packet.pts - base).max(0), duration, false, data)?) }
}

pub fn record(folder: &Path, events: Receiver<Event>) -> std::result::Result<PathBuf, String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let t = unsafe { GetLocalTime() };
    let name = format!(
        "Grabacion {:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let path = folder.join(format!("{name}.mp4"));
    let mut writer: Option<LiveWriter> = None;
    for event in events {
        match event {
            Event::Format(format) => {
                if let Some(live) = writer.take() {
                    live.finish().map_err(|e| e.message().to_string())?;
                }
                writer = Some(LiveWriter::new(&path, &format).map_err(|e| e.message().to_string())?);
            }
            Event::Video(packet) => {
                if let Some(live) = writer.as_mut() {
                    live.write_video(&packet).map_err(|e| e.message().to_string())?;
                }
            }
            Event::Audio(packet) => {
                if let Some(live) = writer.as_mut() {
                    live.write_audio(&packet).map_err(|e| e.message().to_string())?;
                }
            }
        }
    }
    if let Some(live) = writer {
        live.finish().map_err(|e| e.message().to_string())?;
    }
    Ok(path)
}

struct LiveWriter {
    writer: IMFSinkWriter,
    video: u32,
    audio: u32,
    frame: i64,
    base: Option<i64>,
    early_audio: Vec<Packet>,
}

impl LiveWriter {
    fn new(path: &Path, format: &VideoFormat) -> Result<Self> {
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.unwrap();
            attributes.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &attributes)?;
            let video_type = MFCreateMediaType()?;
            set_video_attributes(&video_type, format.width, format.height, format.fps)?;
            video_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            video_type.SetUINT32(&MF_MT_AVG_BITRATE, format.bitrate)?;
            if !format.header.is_empty() {
                video_type.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &format.header)?;
            }
            let video = writer.AddStream(&video_type)?;
            writer.SetInputMediaType(video, &video_type, None)?;
            let audio = add_aac(&writer)?;
            writer.BeginWriting()?;
            Ok(Self {
                writer,
                video,
                audio,
                frame: SECOND / format.fps.max(1) as i64,
                base: None,
                early_audio: Vec::new(),
            })
        }
    }

    fn write_video(&mut self, packet: &Packet) -> Result<()> {
        if self.base.is_none() && !packet.key {
            return Ok(());
        }
        let start = *self.base.get_or_insert(packet.pts);
        for sound in std::mem::take(&mut self.early_audio) {
            write_pcm(&self.writer, self.audio, start, &sound)?;
        }
        unsafe {
            self.writer.WriteSample(
                self.video,
                &sample(packet.pts - start, self.frame, packet.key, &packet.data)?,
            )
        }
    }

    fn write_audio(&mut self, packet: &Packet) -> Result<()> {
        let Some(start) = self.base else {
            self.early_audio.push(packet.clone());
            return Ok(());
        };
        write_pcm(&self.writer, self.audio, start, packet)
    }

    fn finish(self) -> Result<()> {
        unsafe { self.writer.Finalize() }
    }
}

pub fn list_clips(folder: &Path) -> Vec<PathBuf> {
    let mut clips = Vec::new();
    collect_clips(folder, true, &mut clips);
    clips.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    clips.reverse();
    clips
}

fn collect_clips(folder: &Path, nested: bool, clips: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if nested {
                collect_clips(&path, false, clips);
            }
            continue;
        }
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
            && !path
                .file_stem()
                .is_some_and(|n| n.to_string_lossy().contains(" Discord"))
        {
            clips.push(path);
        }
    }
}

pub fn video_format(width: u32, height: u32, fps: u32, bitrate: u32, header: Vec<u8>) -> VideoFormat {
    VideoFormat {
        width,
        height,
        fps,
        bitrate,
        header,
    }
}
