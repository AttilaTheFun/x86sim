"""The mouse wheel / touchpad scroll over simview's screen (cli/libexec/simview.py), passed on to host/indigohid as it
comes: simhid's "wheel" command makes it the gesture every viewer shares (host/indigohid/wheel.h: a finger dragging the
content on an iPhone / iPad, the Digital Crown on an Apple Watch, the remote's arrows on an Apple TV, the pointer's
scroll on a Vision Pro or an iPad with its mouse), the same as the launcher's viewer and the browser view.
GTK hands discrete wheels (and X11 touchpads) over in notches (Gdk.ScrollUnit.WHEEL), Wayland touchpads in surface
pixels; positive = down / right, simhid's sign."""


class Wheel:
    def __init__(self, send):
        """send(line): a simhid line"""
        self.send = send

    def scroll(self, dx, dy, notches, x, y, w, h):
        """dx, dy: GTK's deltas, in notches or surface px; (x, y) the pointer and (w, h) the picture, in surface px"""
        if not dx and not dy:
            return
        w, h = max(w, 1.0), max(h, 1.0)
        nx, ny = min(max(x / w, 0.0), 1.0), min(max(y / h, 0.0), 1.0)
        if notches:
            self.send("wheel notch %.3f %.3f %.5f %.5f" % (dx, dy, nx, ny))
        else:
            self.send("wheel px %.2f %.2f %.5f %.5f %.1f %.1f" % (dx, dy, nx, ny, w, h))

    def end(self):
        """The touchpad's scroll ended (its fingers left it): a finger lifts once caught up (and flings)"""
        self.send("wheel end")

    def lift(self):
        """Let go now (a click on the screen)"""
        self.send("wheel lift")
