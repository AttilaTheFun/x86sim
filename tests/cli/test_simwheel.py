"""cli/libexec/simwheel.py: simview's wheel / touchpad scroll as simhid lines, per platform. Offline: nothing runs on a
phone. The numbers are the launcher's and the browser view's (tools/launcher/gui/src/viewer.rs, share/web/app.js).
    python3 tests/cli/test_simwheel.py"""
import os, sys, unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../cli/libexec"))
import simwheel  # noqa: E402


class Rig:
    def __init__(self, platform):
        self.lines, self.timers, self.n = [], {}, 0
        self.w = simwheel.Wheel(self.lines.append, platform, self.after, self.timers.pop)

    def after(self, ms, fn):
        self.n += 1
        self.timers[self.n] = fn
        return self.n

    def fire(self):
        """runs the timers until none is left (the hold's frames, then the lift)"""
        while self.timers:
            self.timers.pop(min(self.timers))()


def ys(lines):
    return [round(float(l.split()[3]), 4) for l in lines if l.startswith("touch move")]


class Phone(unittest.TestCase):
    def test_notch_moves_in_steps_then_holds_and_lifts(self):
        r = Rig("ios")
        r.w.scroll(0, 1, True, 200, 400, 400, 800)       # a notch down at the middle of a 400x800 picture
        self.assertEqual(r.lines, ["touch down 0.50000 0.50000"])
        r.fire()
        self.assertEqual(r.lines[-1], "touch up 0.50000 0.42700")   # 40 px + the slop (0.023 of the height) up
        moves = ys(r.lines)
        travel = moves[:moves.index(0.427) + 1]
        self.assertTrue(all(0 < a - b <= 12.01 / 800 or a - b <= (a - 0.427) / 3 + 1e-4 for a, b in
                            zip([0.5] + travel, travel)), travel)   # steps of 12 px (or a third of what's left)
        self.assertEqual(moves[len(travel):], [0.4282, 0.427] * 3)  # held still, jittering ~1 pt: no fling
        self.assertIsNone(r.w.finger)
        self.assertEqual(r.timers, {})

    def test_scroll_during_the_hold_carries_on(self):
        r = Rig("ios")
        r.w.scroll(0, 1, True, 200, 400, 400, 800)
        while not r.lines[-1].endswith("0.42820"):        # moved, paused, the hold's first frame
            r.timers.pop(min(r.timers))()
        r.w.scroll(0, 1, True, 200, 400, 400, 800)        # the same finger moves on, no new slop
        r.fire()
        self.assertEqual(r.lines[-1], "touch up 0.50000 0.37700")
        self.assertEqual(sum(l.startswith("touch down") for l in r.lines), 1)

    def test_starts_off_the_edges_and_regrabs(self):
        r = Rig("ios")
        r.w.scroll(0, 0, False, 0, 790, 400, 800)        # at the bottom edge: put down at 0.85, not a system gesture
        self.assertEqual(r.lines[0], "touch down 0.10000 0.85000")
        for _ in range(30):                               # touchpad px up: the finger moves down past 0.92, then again
            r.w.scroll(0, -10, False, 0, 790, 400, 800)
        r.fire()
        ups = [i for i, l in enumerate(r.lines) if l.startswith("touch up")]
        self.assertGreaterEqual(len(ups), 5)             # 300 px + slops over rooms of 56 px: regrabs, the last lift
        for i in ups[:-1]:                                # each at the edge of the room, then down where it began
            self.assertEqual(r.lines[i - 1:i + 2], ["touch move 0.10000 0.92000", "touch up 0.10000 0.92000",
                                                    "touch down 0.10000 0.85000"])
        self.assertTrue(all(0.85 <= y <= 0.9212 for y in ys(r.lines)))

    def test_horizontal(self):
        r = Rig("ios")
        r.w.scroll(20, 0, False, 200, 400, 400, 800)      # right: the finger goes left, 20 px + the slop
        r.fire()
        self.assertEqual(r.lines[-1], "touch up 0.40400 0.50000")

    def test_touchpad_end_lifts_moving(self):
        r = Rig("ios")
        r.w.scroll(0, 30, False, 200, 400, 400, 800)
        r.w.end()                                         # fingers off the touchpad: the finger catches up, then up
        r.fire()
        self.assertEqual(r.lines[-1], "touch up 0.50000 0.43950")   # 30 px + the slop
        self.assertNotIn(0.4407, ys(r.lines))             # no hold before it: UIKit flings

    def test_click_lifts_at_once(self):
        r = Rig("ios")
        r.w.scroll(0, 1, True, 200, 400, 400, 800)
        r.w.lift()
        self.assertEqual(r.lines, ["touch down 0.50000 0.50000", "touch up 0.50000 0.50000"])
        self.assertEqual(r.timers, {})


class Others(unittest.TestCase):
    def test_watch_crown(self):
        r = Rig("watchos")
        r.w.scroll(0, 1, True, 0, 0, 200, 240)
        r.w.scroll(0, -20, False, 0, 0, 200, 240)
        r.w.scroll(5, 0, False, 0, 0, 200, 240)           # sideways: nothing
        self.assertEqual(r.lines, ["crown 8.00 y", "crown -4.00 y"])

    def test_tv_arrows(self):
        r = Rig("tvos")
        r.w.scroll(0, 1, True, 0, 0, 960, 540)
        r.w.scroll(-30, 0, False, 0, 0, 960, 540)
        r.w.scroll(-30, 0, False, 0, 0, 960, 540)
        self.assertEqual(r.lines, ["key down 81", "key up 81", "key down 80", "key up 80"])

    def test_vision_pointer_scroll(self):
        r = Rig("xros")
        r.w.scroll(0, 1, True, 480, 270, 960, 540, device_w=3840)
        self.assertEqual(r.lines, ["pointer at 0.50000 0.50000", "pointer scroll 0.00 80.00"])


if __name__ == "__main__":
    unittest.main()
