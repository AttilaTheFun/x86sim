#!/bin/bash
# x86Sim: build flutter_demo on Linux as a device app (an iPhone .ipa: Flutter builds for the simulator only on a Mac)
# with `x86sim dev flutter build` (after `x86sim dev setup flutter`), for app_install's device-app conversion. A
# device build waits for VoiceOver before it builds its semantics tree: what simax's screen-reader switch is for.
# Usage: tests/apps/flutter_demo/build.sh   (-> $X86SIM_SCRATCH/apps/flutter_demo.ipa, bundle com.x86sim.test.flutterDemo)
# Env: FLUTTER (default: flutter on PATH)
set -eo pipefail
X86SIM_ROOT=${X86SIM_ROOT:-$(cd "$(dirname "$0")/../../.." && pwd)}
. "$X86SIM_ROOT/cli/lib/config.sh"
FL=${FLUTTER:-$(command -v flutter)} || { echo "flutter is not on PATH (set FLUTTER)" >&2; exit 1; }
OUT=${X86SIM_SCRATCH:?}/apps; W=$OUT/flutter_demo-src
rm -rf "$W"; mkdir -p "$W"
cp -r "$X86SIM_ROOT/tests/apps/flutter_demo/lib" "$X86SIM_ROOT/tests/apps/flutter_demo/pubspec.yaml" "$W/"
(cd "$W" && "$FL" create --platforms ios --org com.x86sim.test --project-name flutter_demo . >&2)
FLUTTER=$FL BUNDLE_ID=com.x86sim.test.flutterDemo "$X86SIM_ROOT/cli/x86sim" dev flutter build "$W" >&2
cp "$W/build/ios-linux/Runner.ipa" "$OUT/flutter_demo.ipa"
ls "$OUT/flutter_demo.ipa"
