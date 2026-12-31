use crate::mux::{pack, sample, set_video_attributes};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HANDLE, POINT};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Shell::DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};
use windows::core::{HSTRING, Result, w};

const LIMIT: u64 = 19_900_000;

pub fn copy_last(folder: &Path) -> std::result::Result<PathBuf, String> {
    let clip = newest_clip(folder).ok_or("No hay un clip para copiar.")?;
    copy_clip(&clip)
}

pub fn copy_clip(clip: &Path) -> std::result::Result<PathBuf, String> {
    let ready = prepare(clip)?;
    to_clipboard(&ready).map_err(|e| e.message().to_string())?;
    Ok(ready)
}

fn newest_clip(folder: &Path) -> Option<PathBuf> {
    let mut clips: Vec<_> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
                && !p
                    .file_stem()
                    .is_some_and(|n| n.to_string_lossy().contains(" Discord"))
        })
        .collect();
    clips.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    clips.pop()
}

fn prepare(clip: &Path) -> std::result::Result<PathBuf, String> {
    let size = std::fs::metadata(clip).map_err(|e| e.to_string())?.len();
    if size <= LIMIT {
        return Ok(clip.to_path_buf());
    }
    let copy = clip.with_file_name(format!(
        "{} Discord.mp4",
        clip.file_stem().unwrap_or_default().to_string_lossy()
    ));
    if copy.exists() {
        return Ok(copy);
    }
    shrink(clip, &copy)?;
    Ok(copy)
}

fn shrink(clip: &Path, copy: &Path) -> std::result::Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| e.message().to_string())?;
    }
    let result = (|| {
        let mut room = LIMIT * 88 / 100;
        for _ in 0..3 {
            transcode(clip, copy, room).map_err(|e| format!("{} ({:#010x})", e.message(), e.code().0))?;
            let size = std::fs::metadata(copy).map_err(|e| e.to_string())?.len();
            if size <= LIMIT {
                return Ok(());
            }
            room = room * LIMIT / size * 98 / 100;
        }
        Err("La copia no quedó lo bastante pequeña para Discord.".into())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(copy);
    }
    result
}

fn transcode(clip: &Path, copy: &Path, room: u64) -> Result<()> {
    unsafe {
        let mut reading = None;
        MFCreateAttributes(&mut reading, 2)?;
        let reading = reading.unwrap();
        reading.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        reading.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(clip), &reading)?;

        let (mut video_stream, mut audio_stream) = (None, None);
        for stream in 0..8 {
            let Ok(kind) = reader.GetNativeMediaType(stream, 0) else { break };
            match kind.GetGUID(&MF_MT_MAJOR_TYPE) {
                Ok(MFMediaType_Video) if video_stream.is_none() => video_stream = Some(stream),
                Ok(MFMediaType_Audio) if audio_stream.is_none() => audio_stream = Some(stream),
                _ => {
                    let _ = reader.SetStreamSelection(stream, false);
                }
            }
        }
        let video_stream = video_stream.ok_or_else(|| windows::core::Error::from(MF_E_INVALIDMEDIATYPE))?;
        let native = reader.GetNativeMediaType(video_stream, 0)?;
        let size = native.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(pack(1280, 720));
        let rate = native.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(pack(60, 1));
        let src_fps = ((rate >> 32) as f64 / (rate as u32).max(1) as f64).round() as u32;

        let duration = reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
            .ok()
            .map(|v| v.Anonymous.Anonymous.Anonymous.uhVal as i64)
            .filter(|d| *d > 0)
            .unwrap_or(60 * crate::buffer::SECOND);
        let seconds = (duration.max(1) as f64) / crate::buffer::SECOND as f64;
        let total = (room * 8) as f64 * 0.96 / seconds;
        let audio_rate = if total > 1_200_000.0 { 16_000 } else { 12_000 };
        let video_bitrate = (total - audio_rate as f64 * 8.0).clamp(300_000.0, 12_000_000.0) as u32;
        let (max_h, max_fps) = match video_bitrate {
            0..1_000_000 => (480, 30),
            1_000_000..1_800_000 => (720, 30),
            _ => (720, 60),
        };

        let mut width = (size >> 32) as u32;
        let mut height = size as u32;
        if height > max_h {
            width = width * max_h / height.max(1);
            height = max_h;
        }
        width = width.max(2) & !1;
        height = height.max(2) & !1;
        let fps = src_fps.clamp(1, max_fps);

        let nv12 = MFCreateMediaType()?;
        set_video_attributes(&nv12, width, height, fps)?;
        nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(video_stream, None, &nv12)?;
        reader.SetStreamSelection(video_stream, true)?;

        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(copy), None, None)?;
        let small = MFCreateMediaType()?;
        set_video_attributes(&small, width, height, fps)?;
        small.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        small.SetUINT32(&MF_MT_AVG_BITRATE, video_bitrate)?;
        small.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        let video_out = writer.AddStream(&small)?;
        writer.SetInputMediaType(video_out, &nv12, None)?;

        let mut audio_out = None;
        if let Some(audio_stream) = audio_stream {
            let pcm = MFCreateMediaType()?;
            pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            pcm.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            pcm.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)?;
            if reader.SetCurrentMediaType(audio_stream, None, &pcm).is_ok() {
                reader.SetStreamSelection(audio_stream, true)?;
                let current = reader.GetCurrentMediaType(audio_stream)?;
                let aac = MFCreateMediaType()?;
                aac.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                aac.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                aac.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, audio_rate)?;
                aac.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, current.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(2))?;
                aac.SetUINT32(
                    &MF_MT_AUDIO_SAMPLES_PER_SECOND,
                    current.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(48_000),
                )?;
                let out = writer.AddStream(&aac)?;
                writer.SetInputMediaType(out, &current, None)?;
                audio_out = Some((audio_stream, out));
            }
        }
        writer.BeginWriting()?;

        let frame = crate::buffer::SECOND / fps.max(1) as i64;
        let mut next = 0i64;
        let mut video_ended = false;
        let mut audio_ended = audio_out.is_none();
        while !video_ended || !audio_ended {
            let mut stream = 0;
            let mut flags = 0;
            let mut time = 0;
            let mut sample_out = None;
            reader.ReadSample(
                MF_SOURCE_READER_ANY_STREAM.0 as u32,
                0,
                Some(&mut stream),
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample_out),
            )?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                if stream == video_stream {
                    video_ended = true;
                }
                if audio_out.is_some_and(|(s, _)| s == stream) {
                    audio_ended = true;
                }
            }
            let Some(media) = sample_out else { continue };
            if stream == video_stream {
                if time + frame / 4 < next {
                    continue;
                }
                next = (next + frame).max(time);
                media.SetSampleDuration(frame)?;
                writer.WriteSample(video_out, &media)?;
            } else if let Some((_, out)) = audio_out
                && audio_out.is_some_and(|(s, _)| s == stream)
            {
                writer.WriteSample(out, &media)?;
            }
        }
        writer.Finalize()
    }
}

fn to_clipboard(path: &Path) -> Result<()> {
    let header = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT::default(),
        fNC: false.into(),
        fWide: true.into(),
    };
    let mut data = unsafe { std::slice::from_raw_parts(&header as *const _ as *const u8, size_of::<DROPFILES>()) }.to_vec();
    data.extend(path.as_os_str().encode_wide().chain([0, 0]).flat_map(u16::to_le_bytes));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?;
        let mut opened = false;
        for _ in 0..12 {
            if OpenClipboard(Some(owner)).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        if !opened {
            OpenClipboard(Some(owner))?;
        }
        let result = (|| {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(memory) as *mut u8, data.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(memory.0)))?;
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

#[allow(dead_code)]
fn _keep_sample() {
    let _ = sample(0, 0, false, &[]);
}
