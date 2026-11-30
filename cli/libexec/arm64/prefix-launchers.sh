# Sourced by boot-a64.sh (and tests/cli/prefix-launchers.sh). prefix_launchers <darling> <device dir> <state dir>
# <prefix>: the pids of the Darling launchers (darling shell, and the `timeout` holding one) of this phone's container,
# found by their command line: this device's path, this state dir, or tests/arm64/run.sh's a64home.
# The a64home match is only for launchers of this prefix (their DPREFIX): the AOT builders run tests/arm64/run.sh in
# the shared test prefix (a64testprefix) and every phone boot or stop killed them, mid-build, and once while one was
# starting that container, which left its darlingserver without .init.pid: every AOT build after it refused to start
# ("darlingserver N is still running ... but its .init.pid is missing or invalid", 2026-11-29). A launcher whose
# environment cannot be read (a setuid one) is matched as before.
prefix_launchers() {
	local darling=$1 dev=$2 st=$3 prefix=$4 d p cmd dp
	for d in /proc/[0-9]*; do
		p=${d#/proc/}
		[ -r "$d/cmdline" ] || continue
		cmd=$(tr '\0' '\n' < "$d/cmdline" 2>/dev/null)
		printf '%s\n' "$cmd" | grep -qxF "$darling" || continue
		if printf '%s\n' "$cmd" | grep -q -e "$dev/" -e "$st/"; then
			echo "$p"
		elif printf '%s\n' "$cmd" | grep -q "/a64home"; then
			if [ -r "$d/environ" ] && dp=$(tr '\0' '\n' < "$d/environ" 2>/dev/null); then
				dp=$(printf '%s\n' "$dp" | sed -n 's/^DPREFIX=//p' | head -1)
				[ -n "$dp" ] && [ "$dp" != "$prefix" ] && continue
			fi
			echo "$p"
		fi
	done
}
