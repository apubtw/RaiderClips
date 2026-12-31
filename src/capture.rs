use crate::buffer::{SECOND, Shared};
use crate::clock::now;
use crate::config::Config;
use crate::encoder::Encoder;
use crate::gpu::{self, Converter};
use crate::mux;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Interface, Result, factory};

pub fn run(shared: &Shared, config: &Config, stop: &AtomicBool, report: impl Fn(&str)) {
    let mut last = String::new();
    while !stop.load(Ordering::Relaxed) {
        if let Err(e) = session(shared, config, stop) {
            let text = e.message().to_string();
            if text != last {
                report(&text);
                last = text;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

fn session(shared: &Shared, config: &Config, stop: &AtomicBool) -> Result<()> {
    unsafe {
        let (device, context) = gpu::create_device()?;
        let monitor = gpu::primary_monitor();
        let item: GraphicsCaptureItem =
            factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(monitor)?;
        let size = item.Size()?;
        let src_w = size.Width as u32;
        let src_h = size.Height as u32;
        let width = src_w & !1;
        let height = src_h & !1;
        let fps = config.fps;
        let bitrate = config.bitrate_mbps * 1_000_000;

        let winrt: IDirect3DDevice =
            CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )?;
        let capture = pool.CreateCaptureSession(&item)?;
        let _ = capture.SetIsBorderRequired(false);
        capture.StartCapture()?;

        let converter = Converter::new(&device, &context, src_w, src_h, width, height)?;
        let mut encoder = Encoder::new(&device, width, height, fps, bitrate)?;
        shared.lock().unwrap().set_format(mux::video_format(
            width,
            height,
            fps,
            encoder.bitrate,
            encoder.header.clone(),
        ));

        let start = now();
        let mut frame = 0i64;
        let mut latest: Option<ID3D11Texture2D> = None;

        while !stop.load(Ordering::Relaxed) {
            let next = (frame + 1).max((now() - start) * fps as i64 / SECOND);
            frame = next;
            let pts = start + frame * SECOND / fps as i64;
            wait_until(pts);

            while let Ok(picture) = pool.TryGetNextFrame() {
                let surface = picture.Surface()?;
                let access: IDirect3DDxgiInterfaceAccess = surface.cast()?;
                latest = Some(access.GetInterface()?);
            }

            encoder.poll(|packet| shared.lock().unwrap().push_video(packet))?;
            if let Some(texture) = &latest {
                let nv12 = converter.convert(texture)?;
                let _ = encoder.encode(&nv12, pts)?;
            }
            encoder.poll(|packet| shared.lock().unwrap().push_video(packet))?;
        }
        let _ = capture.Close();
        let _ = pool.Close();
        Ok(())
    }
}

fn wait_until(target: i64) {
    loop {
        let left = target - now();
        if left <= 0 {
            return;
        }
        let ms = (left / 10_000).clamp(1, 8) as u64;
        std::thread::sleep(Duration::from_millis(ms));
    }
}
