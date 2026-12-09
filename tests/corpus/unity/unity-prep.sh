#!/bin/bash
# x86Sim corpus: a Unity project made ready for `x86sim dev build` as an entry asks (run in the checkout).
# Usage: unity-prep.sh PROJECT_DIR EDITOR_VERSION SCENE [--incremental-gc] [--churn]
#   EDITOR_VERSION  the editor that exports it (ProjectVersion.txt), e.g. 6000.3.9f1 as in x86sim#231
#   SCENE           the only scene in the build (Assets/...unity), the first the player loads
#   --incremental-gc  Unity 6's default for new projects (gcIncremental 1)
#   --churn         tests/corpus/unity/X86SimChurn.cs into Assets: managed garbage and 64 threads, so the GC runs
set -eu
proj=$1 ver=$2 scene=$3
shift 3
guid=$(sed -n 's/^guid: //p' "$proj/$scene.meta")
[ -n "$guid" ] || { echo "unity-prep: no guid for $scene" >&2; exit 1; }
printf 'm_EditorVersion: %s\n' "$ver" > "$proj/ProjectSettings/ProjectVersion.txt"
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
for a in "$@"; do
	case $a in
		--incremental-gc) sed -i 's/^  gcIncremental: 0$/  gcIncremental: 1/' "$proj/ProjectSettings/ProjectSettings.asset" ;;
		--churn) mkdir -p "$proj/Assets/X86SimChurn" && cp "${CORPUS:?}/unity/X86SimChurn.cs" "$proj/Assets/X86SimChurn/" ;;
		*) echo "unity-prep: unknown option $a" >&2; exit 2 ;;
	esac
done
