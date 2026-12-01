#!/bin/sh
# The hub's page (tools/launcher/web: React + coss ui) built into tools/launcher/core/src/share/dist, which
# x86sim-serve embeds. dist is committed, so building the Rust side needs no Node; run this after changing the page.
#   build/web.sh           npm ci (the lockfile's exact versions, no install scripts) and build into dist
#   build/web.sh --check   build into a scratch dir and fail when it differs from the committed dist (CI)
#   build/web.sh --test    the page's browser tests too (tests/hub-web, headless Chrome)
# Node: the version in tools/launcher/web/.node-version (22 or newer works).
set -eu
X=$(cd "$(dirname "$0")/.." && pwd)
W=$X/tools/launcher/web
command -v node >/dev/null || { echo "web.sh: node is needed (tools/launcher/web/.node-version)" >&2; exit 1; }
major=$(node -p 'process.versions.node.split(".")[0]')
[ "$major" -ge 22 ] || { echo "web.sh: node $major is too old (22 or newer)" >&2; exit 1; }
cd "$W"
if [ ! -d node_modules ] || [ package-lock.json -nt node_modules/.package-lock.json ]; then
	npm ci --ignore-scripts --no-audit --no-fund >/dev/null
fi
npx tsc --noEmit -p .
case ${1:-} in
--check)
	tmp=$(mktemp -d "${TMPDIR:-/tmp}/x86sim-web.XXXXXX")
	trap 'rm -rf "$tmp"' EXIT
	npx vite build --logLevel warn --outDir "$tmp/dist" --emptyOutDir
	if ! diff -r "$tmp/dist" "$X/tools/launcher/core/src/share/dist" >/dev/null; then
		diff -rq "$tmp/dist" "$X/tools/launcher/core/src/share/dist" || true
		echo "web.sh: core/src/share/dist is not what tools/launcher/web builds: run build/web.sh and commit dist" >&2
		exit 1
	fi
	echo "web.sh: dist matches its source" ;;
*)
	npx vite build --logLevel warn
	echo "web.sh: built $X/tools/launcher/core/src/share/dist" ;;
esac
if [ "${1:-}" = --test ]; then
	node "$X/tests/hub-web/run.mjs"
fi
