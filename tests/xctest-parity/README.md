# XCTest parity suite

`tests/xctest-parity/parity.py` checks that everything a project, a CI script or a report tool can observe of an
XCTest / XCUITest / Swift Testing run on x86Sim is what Apple's simulator produces: xcodebuild's console (stdout and
stderr), its exit status, the files it writes (the products' `.xctestrun`, the derived data's layout, the result
bundle) and every view Apple's tools give of the result bundle. `INVENTORY.md` lists the features and their status.

```sh
tests/xctest-parity/parity.py --quick                 # core scenarios, iOS (a few minutes)
tests/xctest-parity/parity.py                         # every iOS scenario
tests/xctest-parity/parity.py --platform all          # iOS, tvOS, watchOS, visionOS
tests/xctest-parity/parity.py --only 'probe-ui*'      # some scenarios (globs, comma-separated)
tests/xctest-parity/parity.py --compare-only          # the last run again, against the goldens (no new run)
tests/xctest-parity/parity.py --list                  # the scenarios
tests/xctest-parity/parity.py --refresh-apple         # record Apple's side again (needs the Mac)
```

## How a run works

1. **Scenarios** (`scenarios.py`): one xcodebuild command line each, run in a fixture's source directory with the
   platform's device as destination. Fixtures: `tests/apps/XCTestDemo` (hosted, logic and UI tests), its
   `spm-multi` package (four test targets, Swift Testing), and `fixtures/Probe` (XCTest, Swift Testing and XCUITest
   API probes, four test plans, gated crash / hang / early-exit tests switched on through `TEST_RUNNER_PROBE_MODE`).
2. **Builds**: each fixture is built once per platform (`build-for-testing`, cached by the fixture's source hash and
   the stand-in's content) and the scenarios run `test-without-building` against it; a few scenarios build
   themselves (`xcodebuild test`, a broken build).
3. **x86Sim's side**: the same command lines through the `xcodebuild` stand-in (`external/omarchy-apple-dev`) on one
   x86Sim device per platform (`xctp-iphone`, `xctp-tv`, `xctp-watch`, `xctp-vision`, created when missing, booted by
   the stand-in when off, stopped at the end unless `--keep-phone`).
4. **Reading the bundles**: `collect_mac.py` reads each bundle with Apple's tools (below) into one `collected.json`.
5. **Normalizing** (`normalize.py`): explicit masks only (dates, UUIDs, process ids, addresses, the machine's paths,
   each listed with what varies), the same code for both sides.
6. **Comparing**: each artifact field by field (JSON flattened to paths; lists of keyed objects addressed by key;
   console line by line). A difference passes only when the field is volatile on Apple itself (it differed between
   Apple's two runs, `volatile.json`) or an allowlist entry (`allowlist.py`) names it; every allowlist entry quotes the
   docs/TESTING.md "Differences from Xcode" item it stands for, and the suite refuses to run when one does not.
   Report: `~/scratch/xctparity/report/<time>/report.txt` (each differing field per scenario) and one
   `<platform>-<scenario>.diff` per scenario.

## Goldens

`golden/<platform>/<scenario>/` holds Apple's side, normalized, one file per artifact:

| file | what |
|------|------|
| `meta.json` | what produced it: Xcode version and build, the simulator runtime's build, the device type, macOS, xcresulttool's version, the command line (paths as tokens), the environment, the fixture and its source hash, the normalizer's hash, the date |
| `exit.json` | xcodebuild's exit status |
| `stdout.txt`, `stderr.txt` | its console, line by line |
| `products.json` | the products dir (file names, every `.xctestrun`) and the derived data's layout (scenarios with `products`) |
| `file_<name>.txt` | an output file of the run (`-test-enumeration-output-path`, `-resultStreamPath`) |
| `summary.json`, `tests.json`, `test_details.json`, `activities.json`, `insights.json`, `metrics.json` | `xcresulttool get test-results ...` (details and activities per test identifier URL) |
| `build_results.json`, `log_build.json`, `log_action.json`, `log_console.json` | `get build-results`, `get log --type build / action / console` |
| `content_availability.json` | `get content-availability` (`metadata get` crashes on the Mac: not read) |
| `legacy.json` | `get object --legacy`: the whole object graph, every typed reference replaced by its object (logs left out: `log_*`) |
| `attachments_manifest.json`, `attachments_files.json` | `export attachments`: its manifest; each file's size and text (small text) or hash |
| `diagnostics.json` | `export diagnostics`: each file's size and text or hash |
| `coverage.json` | `xccov view --report --json` (bundles with coverage) |
| `info_plist.json`, `bundle_files.json` | the bundle's Info.plist, its files (Data/ objects counted) |
| `volatile.json` | the fields (console: the lines) that differed between Apple's two runs |

A golden is **stale** when its fixture's sources changed since Apple's run (`meta.json` fixture_hash): the scenario
reports `STALE` ("golden stale: re-run --refresh-apple") instead of comparing.

## Refreshing Apple's side (`--refresh-apple`)

Needs the comparison Mac (`X86SIM_MAC` in x86sim.env, ssh BatchMode) with Xcode and its simulator runtimes. It copies
the runner, the collector and the fixtures' sources to `~/x86sim-parity` there, creates the simulators it needs
(`xctp-iphone`, ...: the device types in `parity.py PLATFORMS`), builds each fixture with Xcode (the comparison side:
nothing built there comes back), and runs every scenario twice at once, on two simulators (`<device>` and
`<device>-b`, renamed back when normalized) with their own derived data: the first run becomes the golden, what
differs between the two becomes `volatile.json`. Raw outputs stay in `~/scratch/xctparity/apple-raw`
(`--renormalize` rebuilds the goldens from them after a normalizer change). Only text Apple's tools wrote about our
own fixtures is committed, never Apple binaries.

Re-run it after a new Xcode or runtime, a fixture change (stale goldens) or a new scenario.

## Mac-free mode

(in progress) Every Linux run reads x86Sim's bundles with the Mac's xcresulttool today; the aim is to read them on
Linux, validated against Apple's stored raw bundles: see INVENTORY.md "Result bundles and tools".

## Traps

- Apple's comparison Mac is shared: other sessions' simulators load it; an Apple refresh of all iOS scenarios takes
  about an hour per lane then.
- `xcresulttool` builds a database inside the bundle on its first read; reading one bundle with several calls at once
  races that ("database.sqlite3 couldn't be moved"): `collect_mac.py` makes one call first.
- A UI-test scenario runs the device's `xctest` feature (testmanagerd); keep to one booted phone of the suite's.
