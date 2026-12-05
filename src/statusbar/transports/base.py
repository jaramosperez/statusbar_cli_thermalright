"""Display transport protocol and error types."""

from __future__ import annotations

from typing import Protocol

from PIL import Image

from statusbar.models import OutputMode


class TransportUnavailableError(RuntimeError):
    """Raised when a frame transport cannot open or write (e.g., TRCC USB lock)."""


class FrameTransport(Protocol):
    """Abstract destination for 480x480 rendered frames."""

    @property
    def mode(self) -> OutputMode:
        """Output mode implemented by this transport."""
        ...

    def open(self) -> None:
        """Initialize the transport or raise TransportUnavailableError."""
        ...

    def send_frame(self, image: Image.Image, jpeg_quality: int = 90) -> None:
        """Transmit a 480x480 RGB image frame."""
        ...

    def close(self) -> None:
        """Release underlying device/window resources cleanly."""
        ...
