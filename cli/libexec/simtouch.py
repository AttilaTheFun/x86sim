#!/usr/bin/env python3
"""x86Sim: touches, keys, buttons and text are x86sim-ctl simtouch now (core hid.rs). This runs it with the same
arguments, for the scripts and tests that run cli/libexec/simtouch.py by path."""
import os, sys

here = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
if __name__ == "__main__":  # (an import never runs it)
    # this checkout's build, else the one of the root the caller named (X86SIM_ROOT)
    for root in (here, os.environ.get("X86SIM_ROOT", "")):
        b = os.path.join(root, "tools/launcher/target/release/x86sim-ctl")
        if root and os.access(b, os.X_OK):
            os.execv(b, [b, "simtouch"] + sys.argv[1:])
    sys.exit("x86sim: build the launcher first: cd tools/launcher && cargo build --release")
