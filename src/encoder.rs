use crate::buffer::{Packet, SECOND};
use crate::mux::set_video_attributes;
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{Interface, Result};

pub struct Encoder {
    activate: IMFActivate,
    transform: IMFTransform,
    events: IMFMediaEventGenerator,
    textures: IMFVideoSampleAllocatorEx,
    wanted: u32,
    frame_time: i64,
    pub header: Vec<u8>,
    pub bitrate: u32,
}

impl Encoder {
    pub fn new(device: &ID3D11Device, width: u32, height: u32, fps: u32, bitrate: u32) -> Result<Self> {
        let mut last = windows::core::Error::new(MF_E_TOPO_CODEC_NOT_FOUND, "No hay encoder de video");
        for chip in [true, false] {
            for activate in list_encoders(chip)? {
                match Self::open(&activate, chip, device, width, height, fps, bitrate) {
                    Ok(encoder) => {
                        if !chip {
                            crate::log::write("Sin encoder de GPU. Se usa el de CPU.");
                        }
                        return Ok(encoder);
                    }
                    Err(e) => {
                        let _ = unsafe { activate.ShutdownObject() };
                        last = e;
                    }
                }
            }
        }
        Err(last)
    }

    fn open(
        activate: &IMFActivate,
        chip: bool,
        device: &ID3D11Device,
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
    ) -> Result<Self> {
        unsafe {
            let transform: IMFTransform = activate.ActivateObject()?;
            let mut token = 0u32;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.unwrap();
            manager.ResetDevice(device, token)?;
            if chip {
                transform.GetAttributes()?.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            }

            if let Ok(codec) = transform.cast::<ICodecAPI>() {
                let set = |key, value: VARIANT| {
                    let _ = codec.SetValue(key, &value);
                };
                set(
                    &CODECAPI_AVEncCommonRateControlMode,
                    (eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32).into(),
                );
                set(&CODECAPI_AVEncCommonMeanBitRate, bitrate.into());
                set(&CODECAPI_AVEncCommonMaxBitRate, bitrate.into());
                set(&CODECAPI_AVEncMPVGOPSize, fps.into());
                set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32.into());
                set(&CODECAPI_AVLowLatencyMode, chip.into());
            }

            let output = MFCreateMediaType()?;
            set_video_attributes(&output, width, height, fps)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            transform.SetOutputType(0, &output, 0)?;

            let nv12 = MFCreateMediaType()?;
            set_video_attributes(&nv12, width, height, fps)?;
            nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            transform.SetInputType(0, &nv12, 0)?;

            let mut raw = std::ptr::null_mut();
            MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut raw)?;
            let textures = IMFVideoSampleAllocatorEx::from_raw(raw);
            textures.SetDirectXManager(&manager)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.unwrap();
            attributes.SetUINT32(
                &MF_SA_D3D11_BINDFLAGS,
                windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET.0 as u32,
            )?;
            textures.InitializeSampleAllocatorEx(2, 8, &attributes, &nv12)?;

            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;

            let header = sequence_header(&transform).unwrap_or_default();
            Ok(Self {
                activate: activate.clone(),
                transform: transform.clone(),
                events: transform.cast()?,
                textures,
                wanted: 0,
                frame_time: SECOND / fps as i64,
                header,
                bitrate,
            })
        }
    }

    pub fn poll(&mut self, mut out: impl FnMut(Packet)) -> Result<()> {
        loop {
            let event = match unsafe { self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(e) => e,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(e) => return Err(e),
            };
            unsafe {
                event.GetStatus()?.ok()?;
                match MF_EVENT_TYPE(event.GetType()? as i32) {
                    METransformNeedInput => self.wanted += 1,
                    METransformHaveOutput => {
                        if let Some(packet) = take_output(&self.transform)? {
                            out(packet);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn encode(
        &mut self,
        texture: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
        pts: i64,
    ) -> Result<bool> {
        if self.wanted == 0 {
            return Ok(false);
        }
        unsafe {
            let sample = match self.textures.AllocateSample() {
                Ok(s) => s,
                Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => return Ok(false),
                Err(e) => return Err(e),
            };
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let mut raw = std::ptr::null_mut();
            buffer.GetResource(&windows::Win32::Graphics::Direct3D11::ID3D11Texture2D::IID, &mut raw)?;
            let dest = windows::Win32::Graphics::Direct3D11::ID3D11Texture2D::from_raw(raw);
            let device = dest.GetDevice()?;
            let context = device.GetImmediateContext()?;
            context.CopySubresourceRegion(&dest, buffer.GetSubresourceIndex()?, 0, 0, 0, texture, 0, None);
            sample.SetSampleTime(pts)?;
            sample.SetSampleDuration(self.frame_time)?;
            self.transform.ProcessInput(0, &sample, 0)?;
        }
        self.wanted -= 1;
        Ok(true)
    }
}

fn list_encoders(chip: bool) -> Result<Vec<IMFActivate>> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let kind = if chip {
        MFT_ENUM_FLAG_HARDWARE
    } else {
        MFT_ENUM_FLAG_SYNCMFT
    };
    let mut found = std::ptr::null_mut();
    let mut count = 0;
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            kind | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &mut found,
            &mut count,
        )?;
        let list = (0..count as usize)
            .filter_map(|i| std::ptr::read(found.add(i)))
            .collect();
        CoTaskMemFree(Some(found as _));
        Ok(list)
    }
}

fn sequence_header(transform: &IMFTransform) -> Result<Vec<u8>> {
    unsafe {
        let media = transform.GetOutputCurrentType(0)?;
        let size = media.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)?;
        let mut header = vec![0u8; size as usize];
        media.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut header, None)?;
        Ok(header)
    }
}

fn take_output(transform: &IMFTransform) -> Result<Option<Packet>> {
    unsafe {
        let mut output = [MFT_OUTPUT_DATA_BUFFER::default()];
        let mut status = 0;
        let result = transform.ProcessOutput(0, &mut output, &mut status);
        let sample = ManuallyDrop::take(&mut output[0].pSample);
        ManuallyDrop::drop(&mut output[0].pEvents);
        match result {
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                transform.SetOutputType(0, &transform.GetOutputAvailableType(0, 0)?, 0)?;
                return Ok(None);
            }
            other => other?,
        }
        let Some(sample) = sample else { return Ok(None) };
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data = std::ptr::null_mut();
        let mut length = 0;
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let packet = Packet {
            pts: sample.GetSampleTime()?,
            key: sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0,
            data: std::slice::from_raw_parts(data, length as usize).into(),
        };
        buffer.Unlock()?;
        Ok(Some(packet))
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.activate.ShutdownObject();
        }
    }
}
