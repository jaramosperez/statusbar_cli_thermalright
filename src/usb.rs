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
/// Per-transfer timeout, same as the Python transport (pyusb `timeout=1500`).
pub const USB_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);
/// Handshake response read size, same as the Python transport.
pub const HANDSHAKE_READ_LEN: usize = 1024;
/// Upper bound of zero padding sent to complete an interrupted frame (> one RGB565 frame).
pub const FLUSH_MAX_BYTES: usize = 480 * 480 * 2 + CHUNK_SIZE;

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
            for px in raw.as_chunks::<3>().0 {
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

/// Extract (PM, SUB) panel identifiers from the handshake response.
/// Offsets match the verified Python transport: PM at byte 24, SUB at byte 36.
pub fn parse_handshake_response(resp: &[u8]) -> (Option<u8>, Option<u8>) {
    (resp.get(24).copied(), resp.get(36).copied())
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

    /// One bulk OUT transfer with [`USB_TIMEOUT`]. Dropping the nusb future on
    /// timeout cancels the transfer, so a stalled panel cannot hang the caller.
    fn write_one(&self, intf: &Interface, data: Vec<u8>) -> Result<(), UsbTransportError> {
        let comp = self
            .rt
            .block_on(async {
                tokio::time::timeout(USB_TIMEOUT, intf.bulk_out(self.ep_out, data)).await
            })
            .map_err(|_| UsbTransportError::Unavailable("USB bulk write timed out".to_string()))?;
        comp.status.map_err(|e| {
            UsbTransportError::Unavailable(format!(
                "Thermalright {:04X}:{:04X} write failed (device disconnected or TRCC took over): {e}",
                self.vid, self.pid
            ))
        })
    }

    fn handshake(
        &self,
        intf: &Interface,
    ) -> Result<nusb::transfer::Completion<Vec<u8>>, UsbTransportError> {
        self.write_one(intf, build_handshake_packet().to_vec())?;
        let read = self.rt.block_on(async {
            tokio::time::timeout(
                USB_TIMEOUT,
                intf.bulk_in(self.ep_in, RequestBuffer::new(HANDSHAKE_READ_LEN)),
            )
            .await
        });
        let comp = read.map_err(|_| {
            UsbTransportError::Unavailable(format!(
                "Thermalright {:04X}:{:04X} did not answer the handshake; close TRCC or verify WinUSB driver.",
                self.vid, self.pid
            ))
        })?;
        comp.status.map_err(|e| {
            UsbTransportError::Unavailable(format!("USB handshake read failed: {e}"))
        })?;
        Ok(comp)
    }

    /// Write zeros until the panel stops accepting them or [`FLUSH_MAX_BYTES`] is reached.
    fn flush_partial_frame(&self, intf: &Interface) {
        let mut sent = 0;
        while sent < FLUSH_MAX_BYTES {
            if self.write_one(intf, vec![0u8; CHUNK_SIZE]).is_err() {
                break;
            }
            sent += CHUNK_SIZE;
        }
        log::debug!("flushed {sent} zero bytes");
    }

    /// Discard any pending IN data (short timeout per read).
    fn drain_in(&self, intf: &Interface) {
        for _ in 0..4 {
            let got = self.rt.block_on(async {
                tokio::time::timeout(
                    std::time::Duration::from_millis(100),
                    intf.bulk_in(self.ep_in, RequestBuffer::new(HANDSHAKE_READ_LEN)),
                )
                .await
            });
            match got {
                Ok(c) if c.status.is_ok() && !c.data.is_empty() => {
                    log::debug!("drained {} stale IN bytes", c.data.len());
                }
                _ => break,
            }
        }
    }

    fn bulk_write(&self, intf: &Interface, data: &[u8]) -> Result<(), UsbTransportError> {
        for chunk in iter_bulk_chunks(data, CHUNK_SIZE) {
            self.write_one(intf, chunk.to_vec())?;
        }
        if !data.is_empty() && data.len().is_multiple_of(ZLP_BOUNDARY) {
            self.write_one(intf, Vec::new())?;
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
        format!(
            "Thermalright {:04X}:{:04X} [{}]",
            self.vid, self.pid, fmt_tag
        )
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

        // A previous process killed mid-frame can leave the pipes halted or the panel
        // waiting for the rest of a frame: reset both pipes and drop stale IN data first.
        let _ = intf.clear_halt(self.ep_out);
        let _ = intf.clear_halt(self.ep_in);
        self.drain_in(&intf);

        // Handshake: write 64 bytes, then read the PM/SUB response. Like the Python
        // transport, a missing response fails open() so the engine falls back to preview.
        let comp = match self.handshake(&intf) {
            Ok(c) => c,
            Err(_) => {
                // The panel may still be waiting for the rest of an interrupted frame
                // (its header announced the length): complete it with zeros, then retry.
                log::warn!("USB handshake unanswered; flushing a possibly interrupted frame");
                self.flush_partial_frame(&intf);
                let _ = intf.clear_halt(self.ep_in);
                self.drain_in(&intf);
                self.handshake(&intf)?
            }
        };
        (self.pm, self.sub) = parse_handshake_response(&comp.data);
        self.handshake_response = comp.data;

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

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    // Reference values produced by the verified Python transport
    // (statusbar.transports.thermalright_usb) for the same inputs.
    const PY_HANDSHAKE: &str = "12345678000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000100000000000000";
    const PY_HDR_JPEG_12345: &str = "1234567802000000e0010000e0010000000000000000000000000000000000000000000000000000000000000000000000000000000000000200000039300000";
    const PY_HDR_RGB565_460800: &str = "1234567803000000e0010000e0010000000000000000000000000000000000000000000000000000000000000000000000000000000000000200000000080700";
    const PY_RGB565_LE_SHA256: &str =
        "30b6ab1d9f0b08a3e1b5ab3afd58b395a2016d83153243788d150833db9b0b06";
    const PY_RGB565_BE_SHA256: &str =
        "69e26c93bcb0c9679a64b707b6caf1a7c0b30ff27fd943ada27ff5c9a5fe977d";

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn gradient() -> RgbImage {
        RgbImage::from_fn(480, 480, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        })
    }

    #[test]
    fn handshake_matches_python() {
        assert_eq!(hex(&build_handshake_packet()), PY_HANDSHAKE);
    }

    #[test]
    fn frame_headers_match_python() {
        assert_eq!(
            hex(&build_frame_header(12345, 480, 480, UsbFrameFormat::Jpeg)),
            PY_HDR_JPEG_12345
        );
        assert_eq!(
            hex(&build_frame_header(
                460_800,
                480,
                480,
                UsbFrameFormat::Rgb565
            )),
            PY_HDR_RGB565_460800
        );
    }

    #[test]
    fn rgb565_payloads_match_python() {
        let img = gradient();
        for (fmt, want) in [
            (UsbFrameFormat::Rgb565, PY_RGB565_LE_SHA256),
            (UsbFrameFormat::Rgb565Be, PY_RGB565_BE_SHA256),
        ] {
            let payload = encode_frame_payload(&img, fmt, 90).unwrap();
            assert_eq!(payload.len(), 460_800);
            assert_eq!(hex(&Sha256::digest(&payload)), want, "{fmt:?}");
        }
    }

    /// Return (h, v) sampling factors per component from the JPEG SOF0/SOF1/SOF2 marker.
    fn jpeg_sampling(jpeg: &[u8]) -> Vec<(u8, u8)> {
        let pos = jpeg
            .windows(2)
            .position(|w| w[0] == 0xFF && matches!(w[1], 0xC0..=0xC2))
            .expect("SOF marker");
        let n = jpeg[pos + 9] as usize;
        (0..n)
            .map(|k| {
                let b = jpeg[pos + 10 + 3 * k + 1];
                (b >> 4, b & 0x0F)
            })
            .collect()
    }

    #[test]
    fn jpeg_is_444_like_python_for_crisp_text() {
        let jpeg = encode_frame_payload(&gradient(), UsbFrameFormat::Jpeg, 90).unwrap();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8], "SOI");
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9], "EOI");
        assert_eq!(jpeg_sampling(&jpeg), vec![(1, 1), (1, 1), (1, 1)]);
        let decoded = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (480, 480));
    }

    #[test]
    fn handshake_response_offsets_match_python() {
        let mut resp = vec![0u8; 64];
        resp[24] = 7;
        resp[28] = 99; // decoy: the scaffold used to read SUB here
        resp[36] = 3;
        assert_eq!(parse_handshake_response(&resp), (Some(7), Some(3)));
        assert_eq!(parse_handshake_response(&resp[..30]), (Some(7), None));
        assert_eq!(parse_handshake_response(&[]), (None, None));
    }

    #[test]
    fn bulk_chunks_split_at_16k() {
        let packet = vec![0u8; CHUNK_SIZE * 2 + 10];
        let sizes: Vec<usize> = iter_bulk_chunks(&packet, CHUNK_SIZE)
            .map(<[u8]>::len)
            .collect();
        assert_eq!(sizes, vec![CHUNK_SIZE, CHUNK_SIZE, 10]);
    }
}
