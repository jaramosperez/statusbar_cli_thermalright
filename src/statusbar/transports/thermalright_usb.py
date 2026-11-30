"""Thermalright Grand Vision 360 (87AD:70DB) raw USB bulk frame transport."""

from __future__ import annotations

import io
import struct
from collections.abc import Callable, Iterator
from typing import Any

from PIL import Image

from statusbar.models import OutputMode
from statusbar.transports.base import TransportUnavailableError

MAGIC_BYTES = b"\x12\x34\x56\x78"
CMD_JPEG = 0x02
CMD_RGB565 = 0x03
ENDPOINT_OUT = 0x01
ENDPOINT_IN = 0x81
CHUNK_SIZE = 16384
ZLP_BOUNDARY = 512


def build_handshake_packet() -> bytes:
    """Build the 64-byte initialization handshake packet for 87AD:70DB."""
    buf = bytearray(64)
    buf[0:4] = MAGIC_BYTES
    buf[56] = 0x01
    return bytes(buf)


def build_frame_header(
    payload_len: int,
    *,
    width: int = 480,
    height: int = 480,
    fmt: str = "jpeg",
) -> bytes:
    """Build the 64-byte bulk frame header (`12 34 56 78` magic + LE uint32 fields)."""
    cmd = CMD_JPEG if fmt == "jpeg" else CMD_RGB565
    return MAGIC_BYTES + struct.pack(
        "<III40xII",
        cmd,
        width,
        height,
        0x02,
        payload_len,
    )


def encode_frame_payload(
    image: Image.Image,
    *,
    fmt: str = "jpeg",
    jpeg_quality: int = 90,
) -> bytes:
    """Encode a 480x480 RGB image into JPEG, RGB565 (LE), or RGB565 (BE) bytes."""
    rgb = image.convert("RGB")
    if rgb.size != (480, 480):
        rgb = rgb.resize((480, 480), Image.Resampling.LANCZOS)

    if fmt == "jpeg":
        out = io.BytesIO()
        rgb.save(out, format="JPEG", quality=jpeg_quality, subsampling=0)
        return out.getvalue()

    if fmt in {"rgb565", "rgb565_be"}:
        endian = "<H" if fmt == "rgb565" else ">H"
        raw = rgb.tobytes()
        buf = bytearray((len(raw) // 3) * 2)
        j = 0
        for i in range(0, len(raw), 3):
            r, g, b = raw[i], raw[i + 1], raw[i + 2]
            val = ((r & 0xF8) << 8) | ((g & 0xFC) << 3) | (b >> 3)
            struct.pack_into(endian, buf, j, val)
            j += 2
        return bytes(buf)

    raise ValueError(f"Unsupported frame format: {fmt}")


def iter_bulk_chunks(packet: bytes, chunk_size: int = CHUNK_SIZE) -> Iterator[bytes]:
    """Yield 16 KiB bulk chunks from a concatenated header+payload packet."""
    for offset in range(0, len(packet), chunk_size):
        yield packet[offset : offset + chunk_size]


def _discover_endpoints(dev: Any) -> tuple[int, int]:
    """Discover Bulk OUT and Bulk IN endpoint addresses from the active USB config."""
    try:
        import usb.util

        cfg = dev.get_active_configuration()
        intf = cfg[(0, 0)]
        ep_out = usb.util.find_descriptor(
            intf,
            custom_match=lambda e: (
                usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_OUT
                and usb.util.endpoint_type(e.bmAttributes) == usb.util.ENDPOINT_TYPE_BULK
            ),
        )
        ep_in = usb.util.find_descriptor(
            intf,
            custom_match=lambda e: (
                usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN
                and usb.util.endpoint_type(e.bmAttributes) == usb.util.ENDPOINT_TYPE_BULK
            ),
        )
        out_addr = int(ep_out.bEndpointAddress) if ep_out is not None else ENDPOINT_OUT
        in_addr = int(ep_in.bEndpointAddress) if ep_in is not None else ENDPOINT_IN
        return out_addr, in_addr
    except Exception:
        return ENDPOINT_OUT, ENDPOINT_IN


def _default_usb_finder(vid: int, pid: int) -> Any:
    import libusb_package
    import usb.core

    backend = libusb_package.get_libusb1_backend()
    dev = usb.core.find(idVendor=vid, idProduct=pid, backend=backend)
    if dev is None:
        raise TransportUnavailableError(
            f"Thermalright {vid:04X}:{pid:04X} not found. Verify USB connection and WinUSB driver."
        )
    return dev


class ThermalrightUSBTransport:
    """Direct USB Bulk transport for Thermalright Grand Vision 360 (87AD:70DB)."""

    def __init__(
        self,
        vid: int = 0x87AD,
        pid: int = 0x70DB,
        *,
        fmt: str = "jpeg",
        device_finder: Callable[[int, int], Any] | None = None,
    ) -> None:
        self._vid = vid
        self._pid = pid
        self._fmt = fmt
        self._finder = device_finder or _default_usb_finder
        self._dev: Any | None = None
        self._interface_claimed = False
        self._ep_out = ENDPOINT_OUT
        self._ep_in = ENDPOINT_IN
        self.handshake_response: bytes = b""
        self.pm: int | None = None
        self.sub: int | None = None

    @property
    def mode(self) -> OutputMode:
        return OutputMode.direct_hardware

    @property
    def endpoints(self) -> tuple[int, int]:
        """Return active (Bulk OUT, Bulk IN) endpoint addresses."""
        return self._ep_out, self._ep_in

    @property
    def device_label(self) -> str:
        base = f"Thermalright {self._vid:04X}:{self._pid:04X} [{self._fmt.upper()}]"
        if self.pm is not None and self.sub is not None:
            return f"{base} (PM={self.pm} SUB={self.sub})"
        return base

    def open(self) -> None:
        """Open the USB interface and execute the 64-byte handshake."""
        self.close()
        try:
            dev = self._finder(self._vid, self._pid)
            if hasattr(dev, "is_kernel_driver_active"):
                try:
                    if dev.is_kernel_driver_active(0):
                        dev.detach_kernel_driver(0)
                except Exception:
                    pass
            if hasattr(dev, "set_configuration"):
                try:
                    dev.set_configuration()
                except Exception:
                    pass

            try:
                import usb.util

                usb.util.claim_interface(dev, 0)
                self._interface_claimed = True
            except ImportError:
                self._interface_claimed = False
            except Exception:
                if hasattr(dev, "claim_interface"):
                    dev.claim_interface(0)
                    self._interface_claimed = True

            self._ep_out, self._ep_in = _discover_endpoints(dev)
            dev.write(self._ep_out, build_handshake_packet(), timeout=1500)
            resp = bytes(dev.read(self._ep_in, 1024, timeout=1500) or b"")
            self.handshake_response = resp
            self.pm = resp[24] if len(resp) >= 25 else None
            self.sub = resp[36] if len(resp) >= 37 else None
            self._dev = dev
        except TransportUnavailableError:
            self.close()
            raise
        except Exception as exc:
            self.close()
            raise TransportUnavailableError(
                f"Thermalright {self._vid:04X}:{self._pid:04X} busy or inaccessible; "
                f"close TRCC or verify WinUSB driver ({exc})."
            ) from exc

    def send_frame(self, image: Image.Image, jpeg_quality: int = 90) -> None:
        """Send a 480x480 frame over Bulk OUT in 16 KiB chunks with ZLP handling."""
        if self._dev is None:
            raise TransportUnavailableError("USB device is not open")

        payload = encode_frame_payload(image, fmt=self._fmt, jpeg_quality=jpeg_quality)
        header = build_frame_header(len(payload), width=480, height=480, fmt=self._fmt)
        packet = header + payload

        try:
            for chunk in iter_bulk_chunks(packet, CHUNK_SIZE):
                self._dev.write(self._ep_out, chunk, timeout=1500)
            if len(packet) % ZLP_BOUNDARY == 0:
                self._dev.write(self._ep_out, b"", timeout=1500)
        except Exception as exc:
            self.close()
            raise TransportUnavailableError(
                f"Thermalright {self._vid:04X}:{self._pid:04X} write failed "
                f"(device disconnected or TRCC took over): {exc}"
            ) from exc

    def close(self) -> None:
        """Release claimed USB interface and dispose handle cleanly."""
        dev = self._dev
        self._dev = None
        if dev is None:
            self._interface_claimed = False
            return
        try:
            if self._interface_claimed:
                try:
                    import usb.util

                    usb.util.release_interface(dev, 0)
                except Exception:
                    if hasattr(dev, "release_interface"):
                        dev.release_interface(0)
            if hasattr(dev, "close"):
                dev.close()
        except Exception:
            pass
        finally:
            self._interface_claimed = False
