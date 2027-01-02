use crate::buffer::SECOND;
use std::path::{Path, PathBuf};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, StructuredStorage::PROPVARIANT};
use windows::Win32::System::Variant::VT_I8;
use windows::core::{HSTRING, Result};

pub fn replace(path: &Path, start: f64, end: f64) -> std::result::Result<(), String> {
    if !start.is_finite() || !end.is_finite() || start < 0.0 || end - start < 0.5 {
        return Err("El recorte necesita al menos medio segundo.".into());
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| e.message().to_string())?;
    }
    let tmp = temp_path(path);
    let result = write_trim(path, &tmp, start, end).map_err(|e| e.message().to_string());
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    swap_in(path, &tmp)?;
    let sidecar = path.with_file_name(format!(
        "{} Discord.mp4",
        path.file_stem().unwrap_or_default().to_string_lossy()
    ));
    let _ = std::fs::remove_file(sidecar);
    Ok(())
}

fn temp_path(path: &Path) -> PathBuf {
    path.with_file_name(format!(
        "{}.trim.mp4",
        path.file_stem().unwrap_or_default().to_string_lossy()
    ))
}

fn swap_in(path: &Path, tmp: &Path) -> std::result::Result<(), String> {
    let backup = path.with_file_name(format!(
        "{}.bak.mp4",
        path.file_stem().unwrap_or_default().to_string_lossy()
    ));
    let _ = std::fs::remove_file(&backup);
    std::fs::rename(path, &backup).map_err(|e| e.to_string())?;
    match std::fs::rename(tmp, path) {
        Ok(()) => {
            let _ = std::fs::remove_file(&backup);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::rename(&backup, path);
            let _ = std::fs::remove_file(tmp);
            Err(e.to_string())
        }
    }
}

fn write_trim(src: &Path, dest: &Path, start: f64, end: f64) -> Result<()> {
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(src), None)?;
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
        let video_type = reader.GetNativeMediaType(video_stream, 0)?;
        reader.SetStreamSelection(video_stream, true)?;
        let audio_type = if let Some(audio_stream) = audio_stream {
            reader.SetStreamSelection(audio_stream, true)?;
            Some(reader.GetNativeMediaType(audio_stream, 0)?)
        } else {
            None
        };

        let start_hns = (start * SECOND as f64).round() as i64;
        let end_hns = (end * SECOND as f64).round() as i64;
        seek(&reader, start_hns)?;

        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(dest), None, None)?;
        let video_out = writer.AddStream(&video_type)?;
        writer.SetInputMediaType(video_out, &video_type, None)?;
        let audio_out = if let Some(audio_type) = audio_type.as_ref() {
            let track = writer.AddStream(audio_type)?;
            writer.SetInputMediaType(track, audio_type, None)?;
            Some(track)
        } else {
            None
        };
        writer.BeginWriting()?;

        let mut base = None;
        let mut video_done = false;
        let mut audio_done = audio_out.is_none();
        while !video_done || !audio_done {
            let mut stream = 0u32;
            let mut flags = 0u32;
            let mut time = 0i64;
            let mut sample = None;
            reader.ReadSample(
                MF_SOURCE_READER_ANY_STREAM.0 as u32,
                0,
                Some(&mut stream),
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                if stream == video_stream {
                    video_done = true;
                }
                if audio_stream == Some(stream) {
                    audio_done = true;
                }
            }
            let Some(sample) = sample else { continue };
            let stamp = sample.GetSampleTime().unwrap_or(time);
            if stream == video_stream {
                if stamp >= end_hns {
                    video_done = true;
                    continue;
                }
                if base.is_none() {
                    if stamp + SECOND / 30 < start_hns || !is_key(&sample) {
                        continue;
                    }
                    base = Some(stamp);
                }
                let origin = base.unwrap();
                sample.SetSampleTime((stamp - origin).max(0))?;
                writer.WriteSample(video_out, &sample)?;
            } else if let (Some(audio_stream), Some(audio_out)) = (audio_stream, audio_out)
                && stream == audio_stream
            {
                let Some(origin) = base else { continue };
                if stamp < origin {
                    continue;
                }
                if stamp >= end_hns {
                    audio_done = true;
                    continue;
                }
                sample.SetSampleTime((stamp - origin).max(0))?;
                writer.WriteSample(audio_out, &sample)?;
            }
        }
        if base.is_none() {
            return Err(windows::core::Error::new(
                MF_E_INVALIDMEDIATYPE,
                "No se encontró un punto de corte válido.",
            ));
        }
        writer.Finalize()
    }
}

fn seek(reader: &IMFSourceReader, start_hns: i64) -> Result<()> {
    unsafe {
        let mut position = PROPVARIANT::default();
        (*position.Anonymous.Anonymous).vt = VT_I8;
        (*position.Anonymous.Anonymous).Anonymous.hVal = start_hns;
        reader.SetCurrentPosition(std::ptr::null(), &position)
    }
}

fn is_key(sample: &IMFSample) -> bool {
    unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn trim_replaces_a_copy() {
        let folder = PathBuf::from(r"D:\RaiderClips\Valorant");
        let source = std::fs::read_dir(&folder)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp4")))
            .expect("clip de prueba");
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis();
        let dir = std::env::temp_dir().join(format!("raiderclips-trim-{stamp}"));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("Clip.mp4");
        std::fs::copy(&source, &clip).unwrap();
        let before = std::fs::metadata(&clip).unwrap().len();
        replace(&clip, 5.0, 12.0).expect("trim");
        let after = std::fs::metadata(&clip).unwrap().len();
        assert!(after > 10_000, "trimmed file too small: {after}");
        assert!(after < before, "trimmed file should shrink: {before} -> {after}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
