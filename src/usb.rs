//! Native Windows USB Bulk transport for Thermalright Grand Vision 360 (87AD:70DB) via nusb.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{imageops::FilterType, DynamicImage, RgbImage};
use nusb::transfer::{Direction, EndpointType, RequestBuffer};
use nusb::{Device, Interface};
use thiserror::Error;
use tokio::runtime::{Builder, Runtime};

use crate::models::{OutputMode, UsbFrameFormat};

pub const MAGIC_BYTES: [u8; 4] = [0x12, 0x34, 0x56, 0x78];
pub const CMD_JPEG: u32 = 0x02;
pub const CMD_RGB565: u32 = 0x03;
pub const ENDPOINT_OUT: u8 = 0x01;
pub const ENDPOINT_IN: u8 = 0x81;
pub const CHUNK_SIZE: usize = 16384;
pub const ZLP_BOUNDARY: usize = 512;

#[derive(Debug, Error)]
pub enum UsbTransportError {
    #[error("{0}")]
    Unavailable(String),
    #[error("Image encoding failed: {0}")]
    Encode(String),
}

pub trait FrameTransport: Send {
    fn mode(&self) -> OutputMode;
    fn device_label(&self) -> String;
    fn open(&mut self) -> Result<(), UsbTransportError>;
    fn send_frame(&mut self, image: &RgbImage, jpeg_quality: u8) -> Result<(), UsbTransportError>;
    fn close(&mut self);
}

/// Build the 64-byte initialization handshake packet for 87AD:70DB.
pub fn build_handshake_packet() -> [u8; 64] {
    let mut buf = [0u8; 64];
    buf[0..4].copy_from_slice(&MAGIC_BYTES);
    buf[56] = 0x01;
    buf
}

/// Build the 64-byte bulk frame header (`12 34 56 78` magic + LE u32 fields).
pub fn build_frame_header(
    payload_len: u32,
    width: u32,
    height: u32,
    fmt: UsbFrameFormat,
) -> [u8; 64] {
    let cmd = match fmt {
        UsbFrameFormat::Jpeg => CMD_JPEG,
        UsbFrameFormat::Rgb565 | UsbFrameFormat::Rgb565Be => CMD_RGB565,
    };
    let mut buf = [0u8; 64];
    buf[0..4].copy_from_slice(&MAGIC_BYTES);
    buf[4..8].copy_from_slice(&cmd.to_le_bytes());
    buf[8..12].copy_from_slice(&width.to_le_bytes());
    buf[12..16].copy_from_slice(&height.to_le_bytes());
    // bytes 16..56 are 40 zero bytes
    buf[56..60].copy_from_slice(&2u32.to_le_bytes());
    buf[60..64].copy_from_slice(&payload_len.to_le_bytes());
    buf
}

/// Encode a 480x480 RGB image into JPEG, RGB565 (LE), or RGB565 (BE) bytes.
pub fn encode_frame_payload(
    image: &RgbImage,
    fmt: UsbFrameFormat,
    jpeg_quality: u8,
) -> Result<Vec<u8>, UsbTransportError> {
    let owned;
    let rgb = if image.width() == 480 && image.height() == 480 {
        image
    } else {
        owned = DynamicImage::ImageRgb8(image.clone())
            .resize_exact(480, 480, FilterType::Lanczos3)
            .to_rgb8();
        &owned
    };

    match fmt {
        UsbFrameFormat::Jpeg => {
            let mut out = Vec::with_capacity(48 * 1024);
            let mut encoder = JpegEncoder::new_with_quality(Cursor::new(&mut out), jpeg_quality);
            encoder
                .encode(rgb.as_raw(), 480, 480, image::ExtendedColorType::Rgb8)
                .map_err(|e| UsbTransportError::Encode(e.to_string()))?;
            Ok(out)
        }
        UsbFrameFormat::Rgb565 | UsbFrameFormat::Rgb565Be => {
            let raw = rgb.as_raw();
            let mut buf = Vec::with_capacity((raw.len() / 3) * 2);
            let le = fmt == UsbFrameFormat::Rgb565;
            for px in raw.chunks_exact(3) {
                let r = px[0] as u16;
                let g = px[1] as u16;
                let b = px[2] as u16;
                let val: u16 = ((r & 0xF8) << 8) | ((g & 0xFC) << 3) | (b >> 3);
                if le {
                    buf.extend_from_slice(&val.to_le_bytes());
                } else {
                    buf.extend_from_slice(&val.to_be_bytes());
                }
            }
            Ok(buf)
        }
    }
}

pub fn iter_bulk_chunks(packet: &[u8], chunk_size: usize) -> impl Iterator<Item = &[u8]> {
    packet.chunks(chunk_size.max(1))
}

fn discover_endpoints(dev: &Device) -> (u8, u8) {
    let mut ep_out = None;
    let mut ep_in = None;
    if let Ok(cfg) = dev.active_configuration() {
        for iface in cfg.interfaces() {
            if let Some(alt) = iface.alt_settings().next() {
                for ep in alt.endpoints() {
                    if ep.transfer_type() == EndpointType::Bulk {
                        match ep.direction() {
                            Direction::Out if ep_out.is_none() => ep_out = Some(ep.address()),
                            Direction::In if ep_in.is_none() => ep_in = Some(ep.address()),
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    (ep_out.unwrap_or(ENDPOINT_OUT), ep_in.unwrap_or(ENDPOINT_IN))
}

pub struct ThermalrightUsbTransport {
    vid: u16,
    pid: u16,
    fmt: UsbFrameFormat,
    ep_out: u8,
    ep_in: u8,
    interface: Option<Interface>,
    rt: Runtime,
    pub handshake_response: Vec<u8>,
    pub pm: Option<u8>,
    pub sub: Option<u8>,
}

impl ThermalrightUsbTransport {
    pub fn new(vid: u16, pid: u16, fmt: UsbFrameFormat) -> Result<Self, UsbTransportError> {
        let rt = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| UsbTransportError::Unavailable(format!("Tokio runtime error: {e}")))?;
        Ok(Self {
            vid,
            pid,
            fmt,
            ep_out: ENDPOINT_OUT,
            ep_in: ENDPOINT_IN,
            interface: None,
            rt,
            handshake_response: Vec::new(),
            pm: None,
            sub: None,
        })
    }

    pub fn endpoints(&self) -> (u8, u8) {
        (self.ep_out, self.ep_in)
    }

    fn bulk_write(&self, intf: &Interface, data: &[u8]) -> Result<(), UsbTransportError> {
        for chunk in iter_bulk_chunks(data, CHUNK_SIZE) {
            let fut = intf.bulk_out(self.ep_out, chunk.to_vec());
            let comp = self.rt.block_on(fut);
            comp.status
                .map_err(|e| UsbTransportError::Unavailable(format!("USB bulk write failed: {e}")))?;
        }
        if !data.is_empty() && data.len().is_multiple_of(ZLP_BOUNDARY) {
            let comp = self.rt.block_on(intf.bulk_out(self.ep_out, Vec::new()));
            let _ = comp.status;
        }
        Ok(())
    }
}

impl FrameTransport for ThermalrightUsbTransport {
    fn mode(&self) -> OutputMode {
        OutputMode::DirectHardware
    }

    fn device_label(&self) -> String {
        let fmt_tag = self.fmt.as_str().to_ascii_uppercase();
        if let (Some(pm), Some(sub)) = (self.pm, self.sub) {
            return format!(
                "Thermalright {:04X}:{:04X} [{}] (PM={} SUB={})",
                self.vid, self.pid, fmt_tag, pm, sub
            );
        }
        format!("Thermalright {:04X}:{:04X} [{}]", self.vid, self.pid, fmt_tag)
    }

    fn open(&mut self) -> Result<(), UsbTransportError> {
        let devices = nusb::list_devices()
            .map_err(|e| UsbTransportError::Unavailable(format!("USB enumeration failed: {e}")))?;
        let target = devices
            .into_iter()
            .find(|d| d.vendor_id() == self.vid && d.product_id() == self.pid)
            .ok_or_else(|| {
                UsbTransportError::Unavailable(format!(
                    "Thermalright {:04X}:{:04X} not found. Verify USB connection and WinUSB driver.",
                    self.vid, self.pid
                ))
            })?;

        let dev = target.open().map_err(|e| {
            UsbTransportError::Unavailable(format!(
                "USB open failed (close TRCC if running or verify WinUSB driver): {e}"
            ))
        })?;
        let (out_addr, in_addr) = discover_endpoints(&dev);
        self.ep_out = out_addr;
        self.ep_in = in_addr;

        let intf = dev.claim_interface(0).map_err(|e| {
            UsbTransportError::Unavailable(format!(
                "USB interface busy (close TRCC if running): {e}"
            ))
        })?;

        let hs = build_handshake_packet();
        let write_comp = self.rt.block_on(intf.bulk_out(self.ep_out, hs.to_vec()));
        if let Err(e) = write_comp.status {
            return Err(UsbTransportError::Unavailable(format!(
                "USB handshake write failed: {e}"
            )));
        }

        // Brief read for PM/SUB response (ignore timeout on silent panel variants)
        let read_fut = async {
            tokio::time::timeout(
                std::time::Duration::from_millis(500),
                intf.bulk_in(self.ep_in, RequestBuffer::new(64)),
            )
            .await
        };
        if let Ok(comp) = self.rt.block_on(read_fut) {
            if comp.status.is_ok() {
                self.pm = comp.data.get(24).copied();
                self.sub = comp.data.get(28).copied();
                self.handshake_response = comp.data;
            }
        }

        self.interface = Some(intf);
        Ok(())
    }

    fn send_frame(&mut self, image: &RgbImage, jpeg_quality: u8) -> Result<(), UsbTransportError> {
        let intf = self.interface.clone().ok_or_else(|| {
            UsbTransportError::Unavailable("USB transport is not open".to_string())
        })?;
        let payload = encode_frame_payload(image, self.fmt, jpeg_quality)?;
        let header = build_frame_header(payload.len() as u32, 480, 480, self.fmt);
        let mut packet = Vec::with_capacity(64 + payload.len());
        packet.extend_from_slice(&header);
        packet.extend_from_slice(&payload);
        self.bulk_write(&intf, &packet)
    }

    fn close(&mut self) {
        self.interface = None;
    }
}

impl Drop for ThermalrightUsbTransport {
    fn drop(&mut self) {
        self.close();
    }
}
