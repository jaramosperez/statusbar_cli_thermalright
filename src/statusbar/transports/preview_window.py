"""Optional borderless 480x480 tkinter preview window for TRCC Screen Cast."""

from __future__ import annotations

import io
import threading
from collections.abc import Callable


class PreviewWindow:
    """Runs a lightweight borderless 480x480 draggable desktop window."""

    def __init__(self, frame_provider: Callable[[], bytes]) -> None:
        self._frame_provider = frame_provider
        self._stop_event = threading.Event()
        self._thread: threading.Thread | None = None

    @property
    def is_running(self) -> bool:
        return self._thread is not None and self._thread.is_alive()

    def start(self) -> None:
        """Start the tkinter preview window thread if not already open."""
        if self.is_running:
            return
        self._stop_event.clear()
        self._thread = threading.Thread(target=self._run, name="preview-window", daemon=True)
        self._thread.start()

    def stop(self) -> None:
        """Signal the preview window to close."""
        self._stop_event.set()
        if self._thread is not None:
            self._thread.join(timeout=1.5)
            self._thread = None

    def _run(self) -> None:
        try:
            import tkinter as tk

            from PIL import Image, ImageTk
        except Exception:
            return

        root = tk.Tk()
        root.title("Statusbar 480x480")
        root.geometry("480x480+80+80")
        root.overrideredirect(True)
        root.resizable(False, False)

        label = tk.Label(root, borderwidth=0, highlightthickness=0)
        label.pack(fill="both", expand=True)

        drag = {"x": 0, "y": 0}

        def start_move(event: tk.Event) -> None:
            drag["x"] = event.x
            drag["y"] = event.y

        def do_move(event: tk.Event) -> None:
            x = root.winfo_x() + event.x - drag["x"]
            y = root.winfo_y() + event.y - drag["y"]
            root.geometry(f"+{x}+{y}")

        label.bind("<ButtonPress-1>", start_move)
        label.bind("<B1-Motion>", do_move)

        state: dict[str, object] = {"photo": None}

        def tick() -> None:
            if self._stop_event.is_set():
                root.destroy()
                return
            png_bytes = self._frame_provider()
            if png_bytes:
                try:
                    img = Image.open(io.BytesIO(png_bytes))
                    photo = ImageTk.PhotoImage(img)
                    state["photo"] = photo
                    label.configure(image=photo)
                except Exception:
                    pass
            root.after(100, tick)

        root.after(50, tick)
        root.mainloop()
