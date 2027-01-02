use crate::buffer::{AUDIO_BLOCK, AUDIO_RATE, Packet, Shared};
use crate::clock::now;
use crate::config::Config;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::Result;

pub fn run(shared: &Shared, config: &Config, stop: &AtomicBool, report: impl Fn(&str)) {
    if let Err(e) = capture_loop(shared, config, stop) {
        report(&e.message().to_string());
    }
}

fn capture_loop(shared: &Shared, config: &Config, stop: &AtomicBool) -> Result<()> {
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let speakers = Device::open(&enumerator, eRender, true)?;
        let mic = if config.mic {
            Device::open(&enumerator, eCapture, false).ok()
        } else {
            None
        };

        while !stop.load(Ordering::Relaxed) {
            let mut system = speakers.read()?;
            if let Some(mic) = &mic {
                let mut voice = mic.read()?;
                apply_gain(&mut voice, config.mic_volume);
                mix(&mut system, &voice);
            }
            if !system.is_empty() {
                shared.lock().unwrap().push_audio(Packet {
                    pts: now(),
                    key: false,
                    data: system.into(),
                });
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Ok(())
    }
}

struct Device {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: u16,
    rate: u32,
    bits: u16,
    float: bool,
}

impl Device {
    fn open(enumerator: &IMMDeviceEnumerator, flow: EDataFlow, loopback: bool) -> Result<Self> {
        unsafe {
            let device = enumerator.GetDefaultAudioEndpoint(flow, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format_ptr = client.GetMixFormat()?;
            let format = *format_ptr;
            let float = format.wFormatTag == 3
                || (format.wFormatTag == 0xFFFE && format.wBitsPerSample == 32);
            let flags = if loopback {
                AUDCLNT_STREAMFLAGS_LOOPBACK
            } else {
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
            };
            let wanted = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 2,
                nSamplesPerSec: AUDIO_RATE as u32,
                nAvgBytesPerSec: (AUDIO_RATE * AUDIO_BLOCK) as u32,
                nBlockAlign: AUDIO_BLOCK as u16,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let init = if loopback {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    2_000_000,
                    0,
                    format_ptr,
                    None,
                )
            } else {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    2_000_000,
                    0,
                    &wanted,
                    None,
                )
            };
            init?;
            let capture = client.GetService::<IAudioCaptureClient>()?;
            client.Start()?;
            CoTaskMemFree(Some(format_ptr as _));
            Ok(Self {
                client,
                capture,
                channels: if loopback { format.nChannels } else { 2 },
                rate: if loopback { format.nSamplesPerSec } else { AUDIO_RATE as u32 },
                bits: if loopback { format.wBitsPerSample } else { 16 },
                float: if loopback { float } else { false },
            })
        }
    }

    fn read(&self) -> Result<Vec<u8>> {
        unsafe {
            let mut out = Vec::new();
            loop {
                let packet = self.capture.GetNextPacketSize()?;
                if packet == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    out.extend(std::iter::repeat(0).take(frames as usize * AUDIO_BLOCK as usize));
                } else {
                    let bytes = frames as usize * self.channels as usize * (self.bits as usize / 8);
                    let raw = std::slice::from_raw_parts(data, bytes);
                    out.extend(to_stereo_48k(raw, self.channels, self.rate, self.bits, self.float));
                }
                self.capture.ReleaseBuffer(frames)?;
            }
            Ok(out)
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

fn to_stereo_48k(raw: &[u8], channels: u16, rate: u32, bits: u16, float: bool) -> Vec<u8> {
    let frame_bytes = channels as usize * (bits as usize / 8).max(1);
    if frame_bytes == 0 {
        return Vec::new();
    }
    let frames = raw.len() / frame_bytes;
    let mut stereo = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let frame = &raw[i * frame_bytes..];
        let left = sample_at(frame, 0, bits, float);
        let right = if channels > 1 {
            sample_at(frame, 1, bits, float)
        } else {
            left
        };
        stereo.extend(left.to_le_bytes());
        stereo.extend(right.to_le_bytes());
    }
    if rate == AUDIO_RATE as u32 {
        stereo
    } else {
        resample(&stereo, rate, AUDIO_RATE as u32)
    }
}

fn sample_at(frame: &[u8], channel: usize, bits: u16, float: bool) -> i16 {
    let width = (bits as usize / 8).max(1);
    let start = channel * width;
    if start + width > frame.len() {
        return 0;
    }
    if float && width == 4 {
        let v = f32::from_le_bytes(frame[start..start + 4].try_into().unwrap());
        (v.clamp(-1.0, 1.0) * 32767.0) as i16
    } else if width == 2 {
        i16::from_le_bytes(frame[start..start + 2].try_into().unwrap())
    } else if width == 4 {
        (i32::from_le_bytes(frame[start..start + 4].try_into().unwrap()) >> 16) as i16
    } else {
        0
    }
}

fn resample(input: &[u8], from: u32, to: u32) -> Vec<u8> {
    let frames = input.len() / 4;
    if frames == 0 {
        return Vec::new();
    }
    let out_frames = (frames as u64 * to as u64 / from as u64) as usize;
    let mut out = Vec::with_capacity(out_frames * 4);
    for i in 0..out_frames {
        let src = i as u64 * from as u64 / to as u64;
        let at = (src as usize).min(frames - 1) * 4;
        out.extend_from_slice(&input[at..at + 4]);
    }
    out
}

pub fn preview(volume: u32) -> std::result::Result<(Vec<u8>, bool), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.message().to_string())?;
        let mic = Device::open(&enumerator, eCapture, false).map_err(|e| e.message().to_string())?;
        let need = AUDIO_RATE as usize * AUDIO_BLOCK as usize * 5 / 2;
        let mut pcm = Vec::with_capacity(need);
        let started = std::time::Instant::now();
        while pcm.len() < need && started.elapsed() < std::time::Duration::from_secs(4) {
            let chunk = mic.read().map_err(|e| e.message().to_string())?;
            pcm.extend(chunk);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if pcm.len() < AUDIO_BLOCK as usize {
            return Err("No se pudo usar el micrófono.".into());
        }
        let heard = pcm.chunks_exact(2).any(|sample| {
            i16::from_le_bytes(sample.try_into().unwrap()).unsigned_abs() > 400
        });
        apply_gain(&mut pcm, volume);
        Ok((wav_stereo(AUDIO_RATE as u32, &pcm), heard))
    }
}

fn apply_gain(pcm: &mut [u8], volume: u32) {
    let gain = volume.min(100) as i32;
    if gain == 100 {
        return;
    }
    for sample in pcm.chunks_exact_mut(2) {
        let value = i16::from_le_bytes(sample.try_into().unwrap()) as i32;
        let next = (value * gain / 100).clamp(-32768, 32767) as i16;
        sample.copy_from_slice(&next.to_le_bytes());
    }
}

fn wav_stereo(rate: u32, pcm: &[u8]) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

fn mix(system: &mut Vec<u8>, mic: &[u8]) {
    let n = system.len().min(mic.len()) / 2;
    for i in 0..n {
        let a = i16::from_le_bytes(system[i * 2..i * 2 + 2].try_into().unwrap()) as i32;
        let b = i16::from_le_bytes(mic[i * 2..i * 2 + 2].try_into().unwrap()) as i32;
        let mixed = (a + b).clamp(-32768, 32767) as i16;
        system[i * 2..i * 2 + 2].copy_from_slice(&mixed.to_le_bytes());
    }
}

use windows::Win32::System::Com::CoTaskMemFree;
