"""Explicit local WAV player; the Rust audio gate remains closed until exit + tail.
No microphone, automatic activation, global process kill or acoustic AEC.
"""
import pathlib
import subprocess
import sys
import threading
import time

class OwnedPlayback:
    def __init__(self):
        self._lock = threading.Lock()
        self._active = None
        self._capture_waiter = False

    def active_token(self):
        with self._lock:
            return self._active[0] if self._active else None

    def play(self, router, path):
        path = str(pathlib.Path(path).resolve(strict=True))
        if sys.platform == "darwin":
            args = ["/usr/bin/afplay", path]
        elif sys.platform == "win32":
            args = [sys.executable, "-c",
                    "import sys,winsound; winsound.PlaySound(sys.argv[1],winsound.SND_FILENAME|winsound.SND_NODEFAULT)", path]
        else:
            raise RuntimeError("unsupported native player")
        token = time.monotonic_ns()
        done = threading.Event()
        stopped = threading.Event()
        with self._lock:
            if self._capture_waiter:
                return None
            if self._active is not None:
                raise RuntimeError("player already owned")
            # Rejection means capture wins; there is no child to stop.
            try:
                router.event(op="audio_begin", token=token)
            except RuntimeError:
                return None
            try:
                child = subprocess.Popen(args, stdin=subprocess.DEVNULL,
                                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            except BaseException:
                router.event(op="audio_end", token=token)
                raise
            self._active = (token, child, done, stopped)
        try:
            try:
                rc = child.wait(timeout=60)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=5)
                raise
            if rc and not stopped.is_set():
                raise RuntimeError("native playback failed")
            return not stopped.is_set()
        finally:
            # Never reopen capture while the owned process might still be playing.
            if child.poll() is not None:
                time.sleep(.2)
                with self._lock:
                    router.event(op="audio_end", token=token)
                    self._active = None
                    done.set()

    def interrupt(self, token):
        """Explicit owner action; return True only after the audio gate was released."""
        with self._lock:
            if self._active is None or self._active[0] != token:
                return False
            _, child, done, stopped = self._active
            if child.poll() is None:
                stopped.set()
                child.kill()
        if not done.wait(6):
            raise RuntimeError("player stop not acknowledged; capture remains gated")
        return True

    def begin_capture(self, router, token):
        """Explicit PTT handoff; no PCM may enter until Rust admits the epoch."""
        with self._lock:
            if self._capture_waiter:
                raise RuntimeError("capture handoff already pending")
            self._capture_waiter = True
            active = self._active
        try:
            if active is not None:
                # If natural completion races this call, the reservation still
                # prevents a new player from taking the gate.
                self.interrupt(active[0])
            with self._lock:
                return router.event(op="capture_begin", token=token)
        finally:
            with self._lock:
                self._capture_waiter = False
