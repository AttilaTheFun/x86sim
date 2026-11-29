"""The mouse wheel / touchpad scroll over simview's screen (cli/libexec/simview.py), as host/simhid input lines.
The gesture, numbers and signs of the launcher's viewer (tools/launcher/gui/src/viewer.rs, "mouse wheel / touchpad
scroll over the screen") and the browser view (tools/launcher/core/src/share/web/app.js, "--- wheel").
  - iPhone / iPad: a finger dragging the content. Down at the pointer (kept off the edges, which would be a system
    gesture), moved by the scroll (content follows it: scrolling down moves the finger up), lifted and put down again
    where it began when it nears an edge, lifted after a pause (140 ms) or when the touchpad says the scroll ended.
    simview's finger moves in steps a frame and travels a pan slop more at first, and holds still a moment before a
    pause's lift (no fling: a notch scrolls about its distance); a touchpad's end lifts it moving (UIKit flings, as
    after a real swipe). The launcher's and the browser's finger jump with each event and lift moving.
  - Apple Watch: the Digital Crown (a notch: X86SIM_CROWN_STEP, default 8; positive = towards the bottom).
  - Apple TV: the remote's touch surface: an arrow key a notch (40 px of scroll).
  - Vision Pro: the system pointer's scroll where the pointer is (touches reach nothing there).
GTK hands discrete wheels (and X11 touchpads) over in notches (Gdk.ScrollUnit.WHEEL), Wayland touchpads in surface
pixels: a notch is 40 px, the launcher's line and the browser's DOM_DELTA_LINE."""
import os

NOTCH = 40.0      # px a wheel notch
FRAME_MS = 16     # the finger moves a step a frame ...
STEP = 12.0       # ... of at least this many px (a notch: 4 frames), or a third of the way left
SLOP = 0.023      # of the screen's height (~20 pt): a new finger's extra travel, what UIKit's pan eats first
IDLE_MS = 140     # the finger lifts this long after it stopped ...
HOLD_FRAMES = 6   # ... held still for this many 16 ms frames first (no fling)
JITTER = 0.0012   # of the screen's height (~1 pt): a hold's samples alternate by this


class Wheel:
    def __init__(self, send, platform, after, cancel):
        """send(line): a simhid line; platform: ios watchos tvos xros; after(ms, fn) -> id, cancel(id): a timer"""
        self.send, self.platform, self.after, self.cancel = send, platform, after, cancel
        self.finger = None    # the finger down: start, at (sent), to (where the scroll has taken it), end; normalized
        self.timer = None     # one at a time: the next frame, the pause, or the hold's next frame
        self.moving = False   # the timer is the next frame
        self.size = (1.0, 1.0)
        self.acc = [0.0, 0.0]

    def scroll(self, dx, dy, notches, x, y, w, h, device_w=0):
        """dx, dy: GTK's deltas (positive: right / down), in notches or surface px; (x, y) the pointer and (w, h) the
        picture, in surface px; device_w: the screen's width in device pixels (Vision Pro's pointer scroll)"""
        if notches:
            dx, dy = dx * NOTCH, dy * NOTCH
        if self.platform == "watchos":
            if dy:
                self.send("crown %.2f y" % (dy / NOTCH * float(os.environ.get("X86SIM_CROWN_STEP", "8"))))
            return
        if self.platform == "tvos":
            self.acc[0] += dx
            self.acc[1] += dy
            while abs(self.acc[0]) >= NOTCH or abs(self.acc[1]) >= NOTCH:
                if self.acc[1] >= NOTCH:
                    self.acc[1] -= NOTCH; u = 0x51      # down arrow
                elif self.acc[1] <= -NOTCH:
                    self.acc[1] += NOTCH; u = 0x52      # up
                elif self.acc[0] >= NOTCH:
                    self.acc[0] -= NOTCH; u = 0x4f      # right
                else:
                    self.acc[0] += NOTCH; u = 0x50      # left
                self.send("key down %d" % u)
                self.send("key up %d" % u)
            return
        w, h = max(w, 1.0), max(h, 1.0)
        nx, ny = min(max(x / w, 0.0), 1.0), min(max(y / h, 0.0), 1.0)
        if self.platform == "xros":
            # device points a picture pixel (the device's pixels are 2 a point), as the launcher's pointer scroll
            k = (device_w or w) / w / 2.0
            self.send("pointer at %.5f %.5f" % (nx, ny))
            self.send("pointer scroll %.2f %.2f" % (dx * k, dy * k))
            return
        f = self.finger
        if f is None:
            s = (min(0.9, max(0.1, nx)), min(0.85, max(0.15, ny)))
            f = self.finger = {"start": s, "at": list(s), "to": list(s), "end": False}
            self.send("touch down %.5f %.5f" % s)
            self._slop(dx, dy, w, h)
        f["to"][0] -= dx / w
        f["to"][1] -= dy / h
        f["end"] = False
        if not self.moving:
            self._wait(FRAME_MS, self._tick)

    def _slop(self, dx, dy, w, h):
        """a new finger's travel grows by UIKit's pan slop in the scroll's direction (what a pan eats before it moves
        the content: a notch's 35 pt moved Settings 9-18 pt without it, a single 40 px jump 0)"""
        if dx or dy:
            to = self.finger["to"]
            if abs(dy) >= abs(dx):
                to[1] -= SLOP if dy > 0 else -SLOP
            else:
                to[0] -= (SLOP if dx > 0 else -SLOP) * h / w
        self.size = (w, h)

    def _wait(self, ms, fn):
        if self.timer is not None:
            self.cancel(self.timer)
        self.moving = fn == self._tick
        self.timer = self.after(ms, fn)

    def _tick(self):
        """a frame: the finger a step towards where the scroll has taken it (at most STEP px, or a third of the way)"""
        self.timer, self.moving = None, False
        f = self.finger
        if f is None:
            return False
        (w, h), at, to = self.size, f["at"], f["to"]
        rx, ry = (to[0] - at[0]) * w, (to[1] - at[1]) * h
        dist = (rx * rx + ry * ry) ** 0.5
        if dist < 0.5:
            if f["end"]:
                return self.lift()   # the touchpad's fingers left: up at the speed it had (UIKit flings)
            self._wait(IDLE_MS, self._idle)
            return False
        k = min(1.0, max(STEP, dist / 3) / dist)
        at[0] += rx * k / w
        at[1] += ry * k / h
        x, y = min(0.95, max(0.05, at[0])), min(0.92, max(0.08, at[1]))
        self.send("touch move %.5f %.5f" % (x, y))
        if (x, y) != tuple(at):
            # ran out of screen: lift and grab again where the scroll began, the rest of the travel still to go
            self.send("touch up %.5f %.5f" % (x, y))
            s = f["start"]
            f["to"] = [s[0] + to[0] - x, s[1] + to[1] - y]
            f["at"] = list(s)
            self.send("touch down %.5f %.5f" % s)
            self._slop(-rx, -ry, w, h)
        self._wait(FRAME_MS, self._tick)
        return False

    def _idle(self, n=0):
        """The pause: the finger held still a few frames before it lifts. Moves come only with scroll events, so
        without these samples UIKit's last one is the scroll's last step and it flings at that speed (one notch threw
        Settings a whole screen); a sample at the same place is dropped as no move, so they jitter by ~1 pt."""
        self.timer = None
        if self.finger is None:
            return False
        if n >= HOLD_FRAMES:
            return self.lift()
        x, y = self.finger["at"]
        self.send("touch move %.5f %.5f" % (x, y + (JITTER if n % 2 == 0 else 0)))
        self._wait(FRAME_MS, lambda: self._idle(n + 1))
        return False

    def end(self):
        """The touchpad's scroll ended (its fingers left it): up once the finger has caught up, without the hold"""
        if self.finger is None:
            return
        self.finger["end"] = True
        if not self.moving:
            self.lift()

    def lift(self):
        """The finger up now (the end of the hold, the touchpad's scroll end, or a click on the screen)"""
        if self.timer is not None:
            self.cancel(self.timer)
        self.timer, self.moving = None, False
        if self.finger is not None:
            self.send("touch up %.5f %.5f" % tuple(self.finger["at"]))
            self.finger = None
        return False
