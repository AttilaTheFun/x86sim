#!/bin/bash
# x86Sim: a phone boot / stop (boot-a64.sh stop_prefix) ends only its own container's launchers. 2026-11-29 it also
# killed the AOT builders running tests/arm64/run.sh in the shared test prefix (their command line has a64home too),
# once while one started that container: its darlingserver ran on without .init.pid and every AOT build after it
# failed ("darlingserver N is still running ... but its .init.pid is missing or invalid").
# Stand-in launchers: sh processes whose arguments are the darling path and run.sh's / a phone's arguments.
# Usage: tests/cli/prefix-launchers.sh
set -u
X=$(cd "$(dirname "$0")/../.." && pwd)
. "$X/cli/libexec/arm64/prefix-launchers.sh"
T=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/prefix-launchers.XXXXXX")
DARLING=$T/bin/darling DEV=$T/devices/phone ST=$T/run-a64-phone
PHONE_PREFIX=$T/a64prefix-phone TEST_PREFIX=$T/a64testprefix
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; wait 2>/dev/null; rm -rf "$T"; }
trap cleanup EXIT
# launcher <var> <DPREFIX or -> <args...>: starts a process whose command line is `sh -c <loop> <darling> <args...>`
# and puts its pid in <var> (not in $(...): a background child would hold the substitution's pipe open)
launcher() {
	local var=$1 dp=$2; shift 2
	if [ "$dp" = - ]; then env -u DPREFIX sh -c 'while :; do sleep 0.2; done' "$DARLING" "$@" > /dev/null 2>&1 &
	else env DPREFIX="$dp" sh -c 'while :; do sleep 0.2; done' "$DARLING" "$@" > /dev/null 2>&1 & fi
	pids+=($!)
	printf -v "$var" %s $!
}
launcher phone "$PHONE_PREFIX" shell sh -c "cat $DEV/sim.env"
launcher phone_state "$PHONE_PREFIX" shell sh -c "ls $ST/simhost.cmd"
launcher phone_test "$PHONE_PREFIX" shell env HOME=/Volumes/SystemRoot/x/a64home /bin/true
launcher builder "$TEST_PREFIX" shell env HOME=/Volumes/SystemRoot/x/a64home /Volumes/SystemRoot/x/aotbuilder
launcher noenv - shell env HOME=/Volumes/SystemRoot/x/a64home /bin/true
launcher other "$T/a64prefix-other" shell sh -c "cat $T/devices/other/sim.env"
sleep 0.3
got=$(prefix_launchers "$DARLING" "$DEV" "$ST" "$PHONE_PREFIX" | sort -n | tr '\n' ' ')
want=$(printf '%s\n' "$phone" "$phone_state" "$phone_test" "$noenv" | sort -n | tr '\n' ' ')
fail=0
if [ "$got" != "$want" ]; then
	echo "FAIL: phone stop selects [$got], want [$want] (builder $builder, other phone $other: never)"
	fail=1
fi
# the builders' own prefix: the a64home launchers of that prefix only
got=$(prefix_launchers "$DARLING" "$T/devices/none" "$T/run-none" "$TEST_PREFIX" | sort -n | tr '\n' ' ')
want=$(printf '%s\n' "$builder" "$noenv" | sort -n | tr '\n' ' ')
if [ "$got" != "$want" ]; then
	echo "FAIL: test prefix selects [$got], want [$want]"
	fail=1
fi
[ $fail = 0 ] && echo "ok: prefix_launchers leaves other prefixes' launchers alone"
exit $fail
