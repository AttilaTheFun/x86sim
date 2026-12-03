#!/usr/bin/env python3
"""x86Sim: a watch paired with an iPhone (x86sim pair / unpair / pair_activate / pair_set / list pairs).

Ported to Rust: `x86sim-ctl pairs` (tools/launcher, core pairs.rs). This shim runs it with the same arguments,
output and exit status, for scripts and tests that still run cli/libexec/pairs.py by path.
"""
import os
import sys

# the binary of this script's own checkout (X86SIM_ROOT may name another root, e.g. a test's)
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.realpath(__file__))))
EXE = os.path.join(ROOT, "tools/launcher/target/release/x86sim-ctl")
if __name__ == "__main__":  # (an import never runs it)
    try:
        os.execv(EXE, [EXE, "pairs"] + sys.argv[1:])
    except OSError as e:
        sys.exit("x86sim: %s: %s (build it: cd tools/launcher && cargo build --release)" % (EXE, e.strerror))
