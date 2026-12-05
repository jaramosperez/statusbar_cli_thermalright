"""Unit tests for Thermalright 87AD:70DB USB bulk protocol framing."""

from __future__ import annotations

import struct

import pytest
from PIL import Image

from statusbar.transports.base import TransportUnavailableError
from statusbar.transports.thermalright_usb import (
    CHUNK_SIZE,
    CMD_JPEG,
    CMD_RGB565,
    ENDPOINT_IN,
    ENDPOINT_OUT,
    MAGIC_BYTES,
    ThermalrightUSBTransport,
    build_frame_header,
    build_handshake_packet,
    encode_frame_payload,
    iter_bulk_chunks,
)


class _FakeUSBDevice:
    def __init__(
        self,
        *,
        fail_on_write: bool = False,
        pm: int = 72,
        sub: int = 3,
    ) -> None:
        self.writes: list[tuple[int, bytes]] = []
        self.reads: list[tuple[int, int]] = []
        self.fail_on_write = fail_on_write
        self.closed = False
        resp = bytearray(1024)
        resp[24] = pm
        resp[36] = sub
        self.handshake_resp = bytes(resp)

    def write(self, endpoint: int, data: bytes, timeout: int = 1500) -> int:
        del timeout
        if self.fail_on_write:
            raise OSError("Resource busy (TRCC lock)")
        self.writes.append((endpoint, data))
        return len(data)

    def read(self, endpoint: int, size: int, timeout: int = 1500) -> bytes:
        del timeout
        self.reads.append((endpoint, size))
        return self.handshake_resp[:size]

    def close(self) -> None:
        self.closed = True


def test_handshake_and_frame_header_bytes() -> None:
    hs = build_handshake_packet()
    assert len(hs) == 64
    assert hs[0:4] == MAGIC_BYTES == b"\x12\x34\x56\x78"
    assert hs[56] == 0x01
    assert hs[4:56] == b"\x00" * 52

    hdr_jpg = build_frame_header(12345, fmt="jpeg")
    assert len(hdr_jpg) == 64
    assert hdr_jpg[0:4] == b"\x12\x34\x56\x78"
    cmd, w, h = struct.unpack_from("<III", hdr_jpg, 4)
    flags, length = struct.unpack_from("<II", hdr_jpg, 56)
    assert (cmd, w, h, flags, length) == (CMD_JPEG, 480, 480, 0x02, 12345)

    hdr_565 = build_frame_header(480 * 480 * 2, fmt="rgb565")
    assert hdr_565[0:4] == b"\x12\x34\x56\x78"
    assert struct.unpack_from("<I", hdr_565, 4)[0] == CMD_RGB565


def test_rgb565_le_and_be_encoding_order() -> None:
    # Pure red pixel (255, 0, 0) -> 0xF800 in RGB565
    img = Image.new("RGB", (480, 480), (255, 0, 0))
    le_bytes = encode_frame_payload(img, fmt="rgb565")
    be_bytes = encode_frame_payload(img, fmt="rgb565_be")
    assert len(le_bytes) == 480 * 480 * 2
    assert le_bytes[:2] == b"\x00\xf8"
    assert be_bytes[:2] == b"\xf8\x00"


def test_chunking_handshake_pm_sub_and_open_close() -> None:
    packet_exact = b"x" * (CHUNK_SIZE + 512)
    chunks = list(iter_bulk_chunks(packet_exact, CHUNK_SIZE))
    assert len(chunks) == 2
    assert len(chunks[0]) == CHUNK_SIZE
    assert len(chunks[1]) == 512

    dev = _FakeUSBDevice(pm=72, sub=4)
    transport = ThermalrightUSBTransport(device_finder=lambda v, p: dev)
    transport.open()
    assert dev.writes[0] == (ENDPOINT_OUT, build_handshake_packet())
    assert dev.reads[0] == (ENDPOINT_IN, 1024)
    assert transport.pm == 72
    assert transport.sub == 4
    assert "PM=72 SUB=4" in transport.device_label

    img = Image.new("RGB", (480, 480), (240, 240, 240))
    transport.send_frame(img, jpeg_quality=85)
    assert len(dev.writes) >= 2
    transport.close()
    assert dev.closed is True


def test_zlp_emitted_when_packet_multiple_of_512(monkeypatch: pytest.MonkeyPatch) -> None:
    dev = _FakeUSBDevice()
    transport = ThermalrightUSBTransport(device_finder=lambda v, p: dev)
    transport.open()
    dev.writes.clear()

    # 64-byte header + 448-byte payload = 512 bytes exact multiple
    monkeypatch.setattr(
        "statusbar.transports.thermalright_usb.encode_frame_payload",
        lambda image, fmt="jpeg", jpeg_quality=90: b"a" * 448,
    )
    transport.send_frame(Image.new("RGB", (480, 480)))
    assert dev.writes[-1] == (ENDPOINT_OUT, b"")


def test_contention_raises_actionable_transport_error() -> None:
    busy_dev = _FakeUSBDevice(fail_on_write=True)
    transport = ThermalrightUSBTransport(device_finder=lambda v, p: busy_dev)
    with pytest.raises(TransportUnavailableError, match="TRCC"):
        transport.open()
