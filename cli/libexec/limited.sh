#!/bin/bash
# x86Sim: run a command (the simulator stack) in a systemd user scope with a disk read/write cap and low IO/CPU
# weight (and optionally a memory cap: X86SIM_MEM_MAX, e.g. 6G; unset = none). A cold boot re-reads the runtime from disk whenever the page cache was evicted (~185 MB/s uncapped), which
# stalls the rest of the desktop; every process the stack spawns (apps, mtlvk, darlingserver) stays in the scope.
# X86SIM_IO_MAX bytes/s (default 40M; 0 = no scope), X86SIM_IO_IOPS (default 4000), X86SIM_IO_DEV (default: the
# block device holding the repo), X86SIM_CPU_WEIGHT (default 40; desktop apps are 100).
# X86SIM_CPU_QUOTA (e.g. 400% = four cores; unset = none): CPUQuota. Every scope goes under x86sim.slice, whose
# MemoryMax is X86SIM_TOTAL_MEM_MAX (all devices together; unset = none; set again at each boot, so a change applies
# to the devices already running). Per-device values come from the device's settings (boot-a64.sh, x86sim-ctl limits).
# X86SIM_DEVICE_SWAP (auto|on|off, default auto): may the devices' memory go to swap (MemorySwapMax of the scopes and
# the slice). Swap was always off (MemorySwapMax=0) because swap on a disk made a phone that hit it crawl (every touch
# waited on page-ins) instead of failing clearly. zram is different: compressed RAM (phone memory packs ~4:1 with zstd),
# and without it the OOM killer took devices while zram swap sat free. auto: on when every active swap device is zram,
# off when any disk swap is active; on / off force it. x86Sim never sets up zram itself (docs/LIMITS.md says how).
# Delegate=yes: the scope owns its controllers so a later cgroup.procs join (arm64 boot moves darlingserver in) works.
# systemd is optional: without a reachable user manager (no systemd, or an ssh / container / sudo -u session without
# one) the command runs as it is, uncapped.
if [ "${X86SIM_IO_MAX:-40M}" = 0 ]; then exec "$@"; fi
if ! command -v systemd-run >/dev/null || ! systemctl --user show-environment >/dev/null 2>&1; then
	[ -n "${X86SIM_MEM_MAX:-}${X86SIM_CPU_QUOTA:-}${X86SIM_TOTAL_MEM_MAX:-}" ] && echo "x86sim: no systemd user manager: X86SIM_MEM_MAX / X86SIM_CPU_QUOTA / X86SIM_TOTAL_MEM_MAX not applied (no disk IO cap either)" >&2
	exec "$@"
fi
# only zram swap active (and some): /proc/swaps' first column is /dev/zramN for every line
zram_only() { awk 'NR > 1 { n++; if ($1 !~ /^\/dev\/zram[0-9]+$/) d++ } END { exit !(n > 0 && d == 0) }' /proc/swaps 2>/dev/null; }
case ${X86SIM_DEVICE_SWAP:-auto} in
on|yes|1|true) swap=infinity ;;
off|no|0|false) swap=0 ;;
*) if zram_only; then swap=infinity; else swap=0; fi ;;
esac
if [ -n "${X86SIM_TOTAL_MEM_MAX:-}" ]; then
	systemctl --user set-property --runtime x86sim.slice "MemoryMax=$X86SIM_TOTAL_MEM_MAX" "MemorySwapMax=$swap" >/dev/null 2>&1 ||
		echo "x86sim: X86SIM_TOTAL_MEM_MAX=$X86SIM_TOTAL_MEM_MAX not applied to x86sim.slice" >&2
elif [ "$(systemctl --user show x86sim.slice -p MemoryMax --value 2>/dev/null)" != infinity ] ||
	[ "$(systemctl --user show x86sim.slice -p MemorySwapMax --value 2>/dev/null)" != infinity ]; then
	systemctl --user set-property --runtime x86sim.slice MemoryMax=infinity MemorySwapMax=infinity >/dev/null 2>&1
fi
dev=${X86SIM_IO_DEV:-$(df --output=source "$(dirname "$0")" | tail -1)}
io=${X86SIM_IO_MAX:-40M}
exec systemd-run --user --scope --quiet --collect --unit="x86sim-$$" --slice=x86sim.slice \
	-p Delegate=yes ${X86SIM_CPU_QUOTA:+-p "CPUQuota=$X86SIM_CPU_QUOTA"} \
	-p IOWeight=10 -p "CPUWeight=${X86SIM_CPU_WEIGHT:-40}" \
	-p "IOReadBandwidthMax=$dev $io" -p "IOWriteBandwidthMax=$dev $io" \
	-p "IOReadIOPSMax=$dev ${X86SIM_IO_IOPS:-4000}" ${X86SIM_MEM_MAX:+-p "MemoryMax=$X86SIM_MEM_MAX"} -p "MemorySwapMax=$swap" "$@"
