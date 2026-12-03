#!/bin/bash
# x86Sim: boot watchdog, started in the background by boot-a64.sh for every boot (A64_BOOTWATCH=0: off). A rare boot
# stalls for good before its home screen: the screen stays black, or every process sits idle in its run loop (mach_msg
# receive), nothing crashed (a lost Mach message or wakeup is the suspect; a fresh device's first boot can stall on
# LaunchServices). `x86sim-ctl bootwatch` (tools/launcher/core/src/bootwatch.rs) decides: no frame with anything on it
# A64_STALL_NOFRAME s into the boot (default 180), or no CPU for A64_STALL_IDLE s in a row (default 30) before home.
# Then this saves what the stall looks like to <state>/stall-<time>/ (launchd log, every process's threads: comm,
# wchan, syscall), says so in <state>/bootwatch.log and the boot's log, and restarts the phone, once per
# A64_STALL_COOLDOWN s (default 600: a phone that stalls again is left as it is, for a look). A64_STALL_CORES=1 also
# signals fork children stuck on a futex for their cores (the tool that found the fork-child and workloop hangs).
# The restart runs outside this boot's systemd scope (the stop ends the scope and everything in it).
# A64_STALL_TEST=1 (test): home never counts. Usage: bootwatch.sh <device dir> <state dir> <darling prefix>
D=$1 ST=$2 DPREFIX=$3
X=${X86SIM_ROOT:-$(cd "$(dirname "$0")/../../.." && pwd)}
ph=$(basename "$D"); ph=${ph#device-a64-}
MCP=$X/tools/launcher/target/release/x86sim-mcp
CTL=$X/tools/launcher/target/release/x86sim-ctl
[ -x "$MCP" ] && [ -x "$CTL" ] || exit 0
mcp() {  # mcp TOOL JSON: one tools/call, prints the result text
	{ printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"bootwatch","version":"1"}}}' \
		'{"jsonrpc":"2.0","method":"notifications/initialized"}' \
		"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}"; sleep 2; } |
		"$MCP" 2>/dev/null | tail -1
}
say() { echo "$(date +%T) bootwatch: $*" | tee -a "$ST/bootwatch.log"; }
verdict=$(nice "$CTL" bootwatch "$D" 2>&1); rc=$?
case $rc in
	3) ;;
	4) say "$verdict"; exit 0 ;;
	*) exit 0 ;;
esac
now=$(date +%Y%m%d-%H%M%S); O=$ST/stall-$now; mkdir -p "$O"
cp "$ST/launchd.log" "$O/" 2>/dev/null
for p in /proc/[0-9]*; do
	grep -qsazxF -e "DPREFIX=$DPREFIX" -e "__mldr_sockpath=$DPREFIX/.darlingserver.sock" "$p/environ" 2>/dev/null || continue
	for t in "$p"/task/*; do
		echo "$(cat "$p/comm" 2>/dev/null) ${p#/proc/} ${t##*/} $(cat "$t/comm" 2>/dev/null) $(cat "$t/wchan" 2>/dev/null) $(cut -d' ' -f1-3 "$t/syscall" 2>/dev/null)"
	done
done > "$O/threads.txt" 2>/dev/null
# a process of the phone with a single thread waiting on a futex is a fork child stuck before its exec (launchd's
# spawn children were): a core of it (systemd-coredump; ptrace is not allowed here) shows the lock: the registers
# (the futex address) and the mappings. Its signal handlers may swallow one signal: QUIT, then ABRT, then SEGV.
[ "${A64_STALL_CORES:-0}" = 1 ] && for p in /proc/[0-9]*; do
	grep -qsazxF -e "DPREFIX=$DPREFIX" -e "__mldr_sockpath=$DPREFIX/.darlingserver.sock" "$p/environ" 2>/dev/null || continue
	[ "$(ls "$p/task" 2>/dev/null | wc -l)" = 1 ] && [ "$(cat "$p/wchan" 2>/dev/null)" = __futex_wait ] || continue
	pid=${p#/proc/}
	echo "$pid $(cat "$p/comm" 2>/dev/null)" >> "$O/forkstuck.txt"
	for s in QUIT ABRT SEGV; do kill -s $s "$pid" 2>/dev/null || break; sleep 3; [ -d "$p" ] || break; done
	sleep 2
	coredumpctl --no-pager dump "$pid" -o "$O/core.$pid" > /dev/null 2>&1
done
say "$verdict (diagnostics in $O)"
# a transient scope, not a service: a service's end kills what its main process left running (the restarted boot)
(setsid systemd-run --user --quiet --scope --unit="x86sim-bootwatch-$ph-$now" \
	bash -c "$(declare -f mcp); MCP='$MCP'; mcp sim_restart '{\"phone\":\"$ph\"}' >/dev/null" < /dev/null > /dev/null 2>&1 ||
	setsid bash -c "$(declare -f mcp); MCP='$MCP'; mcp sim_restart '{\"phone\":\"$ph\"}' >/dev/null" < /dev/null > /dev/null 2>&1 &)
