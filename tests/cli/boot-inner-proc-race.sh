#!/bin/bash
# Issue #122: boot-inner.sh's join_prefix_cgroup under set -e must survive a process that exits between its /proc
# scan and its read of that process's cmdline. Runs the function from the real script while another shell keeps
# starting short-lived processes with "darlingserver" in their argv. Needs a writable cgroup.procs for this shell
# (a systemd user session); without one the function returns before the scan and the test is skipped.
set -u
X=$(cd "$(dirname "$0")/../.." && pwd)
cg=$(awk -F: '/^0::/{print $NF; exit}' /proc/self/cgroup)
[ -w "/sys/fs/cgroup$cg/cgroup.procs" ] || { echo "SKIP: no writable cgroup.procs"; exit 0; }
W=$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/x86sim-test.XXXXXX"); trap 'kill $churn 2>/dev/null; rm -rf "$W"' EXIT
{ echo 'set -e'; sed -n '/^join_prefix_cgroup() {/,/^}/p' "$X/cli/libexec/arm64/boot-inner.sh"
  echo 'DPREFIX=/nonexistent-x86sim-test; for i in $(seq 300); do join_prefix_cgroup; done; echo survived'; } > "$W/repro.sh"
grep -q '^join_prefix_cgroup() {' "$W/repro.sh" || { echo "FAIL: join_prefix_cgroup not found"; exit 1; }
( for i in $(seq 20000); do sh -c 'sleep 0.003' darlingserver-churn; done ) & churn=$!
out=$(bash "$W/repro.sh" 2>&1); rc=$?
kill $churn 2>/dev/null; wait $churn 2>/dev/null
if [ $rc -eq 0 ] && [ "${out##*$'\n'}" = survived ]; then echo "ok: join_prefix_cgroup survived 300 scans with churn"; exit 0; fi
echo "FAIL (rc=$rc):"; echo "$out" | tail -5; exit 1
