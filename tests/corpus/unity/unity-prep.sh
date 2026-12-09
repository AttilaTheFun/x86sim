#!/bin/bash
# x86Sim corpus: a Unity project made ready for `x86sim dev build` as an entry asks (run in the checkout).
# Usage: unity-prep.sh PROJECT_DIR EDITOR_VERSION SCENE [OPTION...]
#   EDITOR_VERSION  the editor that exports it (ProjectVersion.txt), e.g. 6000.3.9f1 as in x86sim#231
#   SCENE           the only scene in the build (Assets/...unity), the first the player loads; - keeps the project's
#   --incremental-gc  Unity 6's default for new projects (gcIncremental 1)
#   --churn         tests/corpus/unity/X86SimChurn.cs into Assets: managed garbage and 64 threads, so the GC runs
#   --add FILE.cs   tests/corpus/unity/FILE.cs into Assets/X86Sim (e.g. a script that plays the game by itself;
#                   Editor/FILE.cs: an editor script)
#   --drop PACKAGE  a package out of Packages/manifest.json (an editor-only one that no longer compiles)
#   --embed PACKAGE@VERSION  the package from Unity's registry into Packages/PACKAGE (embedded), to patch it after
#   --define SYMBOL a scripting define symbol for iOS (e.g. URP_COMPATIBILITY_MODE, which Unity 6.3 asks for)
#   --bundle-id ID  the iOS bundle identifier, for a project that has none (the export fails without one)
#   --sed FILE EXPR one sed expression applied to PROJECT_DIR/FILE (e.g. an API the editor no longer has)
set -eu
proj=$1 ver=$2 scene=$3
shift 3
printf 'm_EditorVersion: %s\n' "$ver" > "$proj/ProjectSettings/ProjectVersion.txt"
if [ "$scene" != - ]; then
guid=$(sed -n 's/^guid: //p' "$proj/$scene.meta")
[ -n "$guid" ] || { echo "unity-prep: no guid for $scene" >&2; exit 1; }
cat > "$proj/ProjectSettings/EditorBuildSettings.asset" <<EOT
%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!1045 &1
EditorBuildSettings:
  m_ObjectHideFlags: 0
  serializedVersion: 2
  m_Scenes:
  - enabled: 1
    path: $scene
    guid: $guid
  m_configObjects: {}
EOT
fi
while [ $# -gt 0 ]; do
	a=$1
	shift
	case $a in
		--add) mkdir -p "$(dirname "$proj/Assets/X86Sim/${1:?}")" && cp "${CORPUS:?}/unity/$1" "$proj/Assets/X86Sim/$1"; shift ;;
		--drop) python3 -I -c 'import json,sys; p=sys.argv[1]; m=json.load(open(p)); m["dependencies"].pop(sys.argv[2], None); json.dump(m, open(p, "w"), indent=2)' "$proj/Packages/manifest.json" "${1:?}"
			rm -rf "${proj:?}/Packages/$1"; shift ;;
		--embed) rm -rf "${proj:?}/Packages/${1%@*}" && mkdir -p "$proj/Packages/${1%@*}"
			curl -sfL --retry 3 "https://download.packages.unity.com/${1%@*}/-/${1%@*}-${1#*@}.tgz" | tar xz -C "$proj/Packages/${1%@*}" --strip-components 1; shift ;;
		--define) python3 -I - "$proj/ProjectSettings/ProjectSettings.asset" "${1:?}" <<'EOP'
import re, sys
p, sym = sys.argv[1], sys.argv[2]
s = open(p).read()
m = re.search(r"^  scriptingDefineSymbols:( \{\})?\n((?:    .*\n)*)", s, re.M)
lines = [l for l in m.group(2).splitlines() if l]
# keyed by name (iPhone) since 2021.2's settings, by BuildTargetGroup number (iPhone = 4) before
key = "4" if any(re.match(r"    \d+:", l) for l in lines) else "iPhone"
ios = [i for i, l in enumerate(lines) if l.startswith("    %s:" % key)]
if ios:
    have = lines[ios[0]].split(":", 1)[1].strip()
    if sym not in have.split(";"):
        lines[ios[0]] = "    %s: %s" % (key, (have + ";" if have else "") + sym)
else:
    lines.append("    %s: %s" % (key, sym))
s = s[:m.start()] + "  scriptingDefineSymbols:\n" + "".join(l + "\n" for l in lines) + s[m.end():]
open(p, "w").write(s)
EOP
			shift ;;
		--bundle-id) sed -i "/^  applicationIdentifier:/,/^  [^ ]/s/^    iPhone:.*/    iPhone: ${1:?}/" "$proj/ProjectSettings/ProjectSettings.asset"; shift ;;
		--sed) f=$proj/${1:?}; sed -i "${2:?}" "$f"; shift 2 ;;
		--incremental-gc) sed -i 's/^  gcIncremental: 0$/  gcIncremental: 1/' "$proj/ProjectSettings/ProjectSettings.asset" ;;
		--churn) mkdir -p "$proj/Assets/X86SimChurn" && cp "${CORPUS:?}/unity/X86SimChurn.cs" "$proj/Assets/X86SimChurn/" ;;
		*) echo "unity-prep: unknown option $a" >&2; exit 2 ;;
	esac
done
