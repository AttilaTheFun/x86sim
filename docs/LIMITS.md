# Resource limits

x86Sim checks the host's limits before every boot, whatever starts it: the web hub, the MCP server (`sim_start`,
`sim_restart`, the pool), `x86sim start`, `x86sim pool up`, `x86sim test` (its clone pool), the stand-in `xcodebuild`
(through `x86sim test`), and `cli/libexec/arm64/boot-a64.sh` started by hand. Each device also runs in a systemd user
scope with its own caps.

## Host-wide limits

Set once for the whole machine, in `~/.config/x86sim/limits.env` (`x86sim limits set`, or the web hub: the pill next to
**Devices**, owner only). `x86sim.env` in a checkout and the environment override the file, in that order.

| Setting | Default | What |
|---|---|---|
| `X86SIM_MAX_DEVICES` | `0` (no limit) | Devices running at once, from every entry point and every checkout or worktree of this user |
| `X86SIM_COUNT_WATCHES` | `1` | A running Apple Watch counts toward `X86SIM_MAX_DEVICES` (`0`: watches are free) |
| `X86SIM_MIN_FREE_MEM` | `3G` | A boot starts only while `MemAvailable` is at least this (`0`: off) |
| `X86SIM_MAX_LOAD` | `2x` | A boot starts only while the 1-minute load average is under this: `2x` = twice the CPU count, or a plain number (`0`: off) |
| `X86SIM_TOTAL_MEM_MAX` | none | Memory for all devices together: `MemoryMax` of `x86sim.slice`, the parent of every device's scope. Set again at each boot, so a change reaches the devices already running |
| `X86SIM_DEVICE_SWAP` | `auto` | May devices swap (`MemorySwapMax` of each scope and of the slice): `auto` = only when every active swap device is zram, `on`, `off` ([Many devices on one host](#many-devices-on-one-host)) |

Sizes are systemd's: `512M`, `5G`; a plain number is MB for `X86SIM_MIN_FREE_MEM`.

```sh
x86sim limits                       # the limits, what is in use, and whether a boot would start now
x86sim limits set X86SIM_MAX_DEVICES=3 X86SIM_MIN_FREE_MEM=5G X86SIM_MAX_LOAD=2x
x86sim limits set X86SIM_TOTAL_MEM_MAX=   # empty: back to the default
x86sim limits check [NAME]          # exit 3 and the reason when a boot would be refused now
```

## Per-device caps

Each device's scope (`cli/libexec/limited.sh`) takes its own values from the device's `launcher.json`; an empty one
falls back to the host-wide variable of the same name (`limits.env`, `x86sim.env`), then to the default. They apply at
the device's next start.

| Field (`launcher.json`) | Variable | Default | systemd property |
|---|---|---|---|
| `mem_max` | `X86SIM_MEM_MAX` | `12G` | `MemoryMax`; `infinity`: none. `MemorySwapMax` follows `X86SIM_DEVICE_SWAP` |
| `cpu_quota` | `X86SIM_CPU_QUOTA` | none | `CPUQuota`, e.g. `400%` = four cores |
| `cpu_weight` | `X86SIM_CPU_WEIGHT` | `40` | `CPUWeight` (desktop apps: 100) |
| `io_max` | `X86SIM_IO_MAX` | `40M` | `IOReadBandwidthMax` / `IOWriteBandwidthMax` (`0`: no scope at all) |
| `io_iops` | `X86SIM_IO_IOPS` | `4000` | `IOReadIOPSMax` |

Set them with `x86sim limits device NAME cpu_quota=400% mem_max=6G` (empty value: the default), the MCP `sim_limits`
tool, or the device page's **Limits** fold in the web hub. A variable in the environment of the process that boots the
device wins over the device's setting.

Check what a running device got: `systemctl --user show x86sim-<pid>.scope -p MemoryMax -p CPUQuotaPerSecUSec`
(the scope's name is in `systemctl --user list-units 'x86sim-*'`).

Without a systemd user manager (no systemd, an ssh / container / `sudo -u` session) there is no scope: the per-device
caps and `X86SIM_TOTAL_MEM_MAX` are not applied (a warning says so); the host-wide boot checks still are.

## Many devices on one host

Two host settings let more devices fit. x86Sim never changes them on its own; both need root.

**Swap on zram.** Devices never swapped (`MemorySwapMax=0`): swap on a disk made a device that hit it crawl, every
touch waiting on page-ins. zram is swap in compressed RAM, and device memory compresses about 4:1 with zstd. Without
it the out-of-memory killer took devices while zram swap was still free; with zram at half of RAM, 10-12 devices fit
in 16 GB. So `X86SIM_DEVICE_SWAP=auto` (the default) lets devices swap only when every active swap device is zram. With
any disk swap active they don't, as before; `on` allows it anyway, `off` never. `x86sim limits` shows which applies
and why.

To add zram (Fedora and others ship it already; check `swapon --show`), with systemd's zram-generator:

```sh
sudo tee /etc/systemd/zram-generator.conf <<'CONF'
[zram0]
zram-size = ram / 2
compression-algorithm = zstd
swap-priority = 100
CONF
sudo systemctl daemon-reload && sudo systemctl start systemd-zram-setup@zram0.service
```

Some cloud images forbid swap to user services (`memory.swap.max=0` on `user.slice`, set again at every boot): there
devices cannot swap whatever this setting says, until that is lifted
(`sudo systemctl set-property user.slice MemorySwapMax=infinity`).

**KSM.** Devices share identical memory pages through KSM (`x86sim pool ksm on`, see [USAGE.md](USAGE.md#device-pool)).
ksmd scans 1000 pages every 20 ms while devices boot. Once they are up, little of their memory changes, and 100 pages a
scan keeps merging going for about a tenth of ksmd's CPU (not measured on x86Sim's own hosts yet). `pool up` slows it after the last boot
when it may write the setting, and otherwise says to run `x86sim pool ksm idle` (sudo); `pool ksm boot` sets 1000 again.
`X86SIM_KSM_IDLE_SCAN` changes the idle rate.

## At a limit

| Entry point | At a limit |
|---|---|
| web hub Start / Restart | refused; the reason shows as a message |
| MCP `sim_start` | refused with the reason; `wait_s` waits up to that long for room first |
| MCP `sim_restart`, `x86sim-aot sim restart` | the device keeps its slot across the restart; refused only if it was not running and there is no room |
| `x86sim start NAME [--wait S]` | refused (exit 1, the reason), or waits up to S seconds |
| `x86sim pool up N` | boots as many as fit and stops there, saying why (as for memory). `--force` passes the pool's own memory reserve, never the host limits. Its reserve is the larger of 3 GB and `X86SIM_MIN_FREE_MEM` |
| `x86sim test` (clones), stand-in `xcodebuild` | go through the pool: fewer clones, the rest of the tests run on the device itself |
| `boot-a64.sh` by hand | exit 3 with the reason; `X86SIM_LIMITS_WAIT=S` waits up to S seconds |

`X86SIM_LIMITS=0` in the environment turns the checks off for that boot (the only way past them).

## How the count works

`tools/launcher/core/src/limits.rs` is the one implementation: `x86sim limits` and `boot-a64.sh` run it as
`x86sim-ctl limits` (`cli/libexec/limits.py` is a shim that runs that), and the launcher, hub, MCP and pool call it
directly.

- A device counts while its `darlingserver` runs (the one whose environment names `X86SIM_DEVICE`; AOT builders and
  other prefixes name no device), or while a boot that passed the check is still starting: a *claim* in
  `$XDG_RUNTIME_DIR/x86sim-limits/claims.json`, valid while the process that made it lives (and, for a claim with a
  TTL, until it runs out).
- Every check takes `flock` on `$XDG_RUNTIME_DIR/x86sim-limits/lock`, counts, decides and writes its claim before
  letting go. Two boots racing for the last slot take the lock in turn and the second sees the first's claim
  (`tests/cli/test_limits.py` races two processes for one slot). Older checkouts' Python `limits.py` uses the same
  lock and claims file, so boots from both honour each other's claims.
- The hub, MCP and CLI check (and claim, for 2 minutes) in their own process before they spawn `boot-a64.sh`, so a
  refusal comes back at once; `boot-a64.sh` checks again, finds that claim for its device and takes it over with its
  own pid. A device that already runs, or holds a claim, always passes (a restart).

Read-only views: `x86sim limits [--json]`, `x86sim check` (a **Limits** line, Warn while a boot would be refused),
MCP `sim_limits`, `phones_list` and `pool_status` (`limits`, and `room_for` counts the device limit too), the hub's pill.
