use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
use windows::core::PCWSTR;

pub fn clip_saved() {
    let volume = crate::config::load().map(|cfg| cfg.beep_volume).unwrap_or(25);
    play(volume);
}

pub fn play(volume: u32) {
    if volume == 0 {
        return;
    }
    std::thread::spawn(move || {
        play_wav(&clip_beep(volume.min(100)));
    });
}

pub fn play_wav(wav: &[u8]) {
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr() as *const u16),
            None,
            SND_MEMORY | SND_SYNC | SND_NODEFAULT,
        );
    }
}

fn clip_beep(volume: u32) -> Vec<u8> {
    let rate = 44_100u32;
    let gain = (volume as f32 / 100.0) * 0.32;
    let first = tone(rate, 0.08, 880.0, gain);
    let gap = vec![0u8; (rate as f32 * 0.025) as usize * 2];
    let second = tone(rate, 0.12, 1320.0, gain * 1.08);
    let mut pcm = first;
    pcm.extend_from_slice(&gap);
    pcm.extend_from_slice(&second);
    wav_from_pcm(rate, &pcm)
}

fn tone(rate: u32, seconds: f32, freq: f32, volume: f32) -> Vec<u8> {
    let samples = (rate as f32 * seconds) as u32;
    let fade = (rate as f32 * 0.01) as u32;
    let mut pcm = Vec::with_capacity(samples as usize * 2);
    for i in 0..samples {
        let t = i as f32 / rate as f32;
        let env = if i < fade {
            i as f32 / fade as f32
        } else if i + fade > samples {
            (samples - i) as f32 / fade as f32
        } else {
            1.0
        };
        let sample = (t * freq * std::f32::consts::TAU).sin() * env * volume;
        pcm.extend_from_slice(&((sample * i16::MAX as f32) as i16).to_le_bytes());
    }
    pcm
}

fn wav_from_pcm(rate: u32, pcm: &[u8]) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}
