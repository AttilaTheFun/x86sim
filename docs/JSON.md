# x86Sim's JSON

<!-- fields snapshot -->
`snapshot`

| field | type | present | meaning |
|---|---|---|---|
| `animating` | boolean | optional | an app was in the middle of an animation (a push, a sheet coming up) when it answered |
| `busy` | [string] | optional | processes on screen that did not answer in time (busy main thread) |
| `display` | string | optional | a two-screen phone: which screen is in use ("inner" unfolded, "outer" folded) |
| `elements` | [El] | always |  |
| `focus` | [number × 4] | optional | where the focus engine's focus is (tvOS: what the remote's select acts on), x, y, width, height |
| `front` | [string] | always | apps on screen (bundle ids), front-most first; SpringBoard means the home screen |
| `hidden` | [any] | optional | SnapOpts::full: interactive views VoiceOver cannot reach (simax `hidden`, with `app` and `pid` added) |
| `locked` | boolean | optional | the device is locked: the Lock Screen (Cover Sheet) is up and apps are behind it |
| `ms` | integer | always | how long the snapshot took |
| `ocr` | OcrInfo | optional | text read from the frame (OCR): which frame, how long it took, what was read |
| `overlay` | boolean | always | SpringBoard shows something over the apps (an alert, a banner, Control Center, the app switcher) |
| `phone` | string | always |  |
| `platform` | string | optional | ios, tvos, watchos, xros |
| `rev` | string | optional | a signature of what is on screen: the same elements in the same places give the same `rev`, so a caller can tell "did the screen change" without comparing two snapshots (see `Snapshot::signature`) |
| `rot` | integer | optional | the front app's interface orientation as a turn of the panel (0 portrait, 90, 180, 270): `screen` and points given to tap / swipe are in it |
| `schema` | 1 | always | the layout version of this JSON |
| `screen` | [number, number] | always | screen size in points (the interface orientation's) |

`El`

One element on screen. Frames are in screen points (UIKit's, of the current interface orientation).

| field | type | present | meaning |
|---|---|---|---|
| `app` | string | always | the app (bundle id) whose process draws it |
| `container` | string | optional |  |
| `covered` | boolean | optional | under another app's window (iPadOS windowed apps / Stage Manager): not visible, a touch there hits that window |
| `empty` | boolean | optional | a table / collection view on screen that shows no cell (yet): its rows are usually still loading |
| `enabled` | boolean | optional |  |
| `focused` | boolean | optional |  |
| `frame` | [number × 4] | always | x, y, width, height |
| `frame_url` | string | optional | web content of an iframe: the frame's URL |
| `hint` | string | optional |  |
| `href` | string | optional |  |
| `id` | string | optional |  |
| `key` | string | optional | what stays the same while the object behind it may not (simax): a table / collection cell's index path ("<list>:<section>.<row>/<role><n>"), a DOM node's identity ("dom:<document tag>.<n>"); refs follow it |
| `label` | string | optional |  |
| `layer` | string | always | where it is: "app", "system" (SpringBoard over everything: alerts, banners, Control Center, app switcher), "window" (SpringBoard's chrome of iPadOS app windows: window controls, resize grabbers, the windows behind), "home" (home screen, dock, App Library), "status" (status bar) |
| `more` | any | optional | the inspector's extras (SnapOpts::full; simax `more`): language, custom actions, rotors, view / controller class, container path, text font / color / truncation (axinspect.rs, axaudit.rs) |
| `ocr` | boolean | optional | text read from the pixels (OCR: ocr.rs), not an accessibility element |
| `offscreen` | boolean | optional |  |
| `oid` | string | always | the process-local object (simax's oid): the same object keeps its ref |
| `pid` | integer | always |  |
| `ref` | string | always |  |
| `role` | string | always |  |
| `rot` | integer | optional | the interface orientation of its window as a turn of the panel (0, 90, 180, 270; hid::orientation_rot's convention): its frame is in that orientation's coordinates |
| `selected` | boolean | optional |  |
| `value` | string | optional |  |
| `web` | boolean | optional |  |
| `window` | string | always | the window it is in (class name) |

`OcrInfo`

What OCR did for a snapshot

| field | type | present | meaning |
|---|---|---|---|
| `added` | integer | always | text elements added |
| `cached` | boolean | optional | the frame had been read already (an earlier snapshot of the same frame): nothing was read now |
| `error` | string | optional |  |
| `frame` | integer | always | the frame read (the frame ring's sequence number) |
| `ms` | integer | always | how long reading the frame took (also when the answer came from the cache of that frame) |
| `screen` | boolean | optional | the whole screen was read (snapshot ocr=true), else only views with no elements |
| `views` | [string] | optional | the views read: class and frame |
<!-- /fields -->

<!-- fields outcome -->
`outcome`

What an action (tap, type, scroll ...) answers: `--json` on the command line

| field | type | present | meaning |
|---|---|---|---|
| `did` | string | always | what was done, one line |
| `diff` | string | optional |  |
| `schema` | 1 | always | the layout version of this JSON |
| `screen` | Snapshot | optional | the screen after it settled (None when the action asked for none) |

`El`

One element on screen. Frames are in screen points (UIKit's, of the current interface orientation).

| field | type | present | meaning |
|---|---|---|---|
| `app` | string | always | the app (bundle id) whose process draws it |
| `container` | string | optional |  |
| `covered` | boolean | optional | under another app's window (iPadOS windowed apps / Stage Manager): not visible, a touch there hits that window |
| `empty` | boolean | optional | a table / collection view on screen that shows no cell (yet): its rows are usually still loading |
| `enabled` | boolean | optional |  |
| `focused` | boolean | optional |  |
| `frame` | [number × 4] | always | x, y, width, height |
| `frame_url` | string | optional | web content of an iframe: the frame's URL |
| `hint` | string | optional |  |
| `href` | string | optional |  |
| `id` | string | optional |  |
| `key` | string | optional | what stays the same while the object behind it may not (simax): a table / collection cell's index path ("<list>:<section>.<row>/<role><n>"), a DOM node's identity ("dom:<document tag>.<n>"); refs follow it |
| `label` | string | optional |  |
| `layer` | string | always | where it is: "app", "system" (SpringBoard over everything: alerts, banners, Control Center, app switcher), "window" (SpringBoard's chrome of iPadOS app windows: window controls, resize grabbers, the windows behind), "home" (home screen, dock, App Library), "status" (status bar) |
| `more` | any | optional | the inspector's extras (SnapOpts::full; simax `more`): language, custom actions, rotors, view / controller class, container path, text font / color / truncation (axinspect.rs, axaudit.rs) |
| `ocr` | boolean | optional | text read from the pixels (OCR: ocr.rs), not an accessibility element |
| `offscreen` | boolean | optional |  |
| `oid` | string | always | the process-local object (simax's oid): the same object keeps its ref |
| `pid` | integer | always |  |
| `ref` | string | always |  |
| `role` | string | always |  |
| `rot` | integer | optional | the interface orientation of its window as a turn of the panel (0, 90, 180, 270; hid::orientation_rot's convention): its frame is in that orientation's coordinates |
| `selected` | boolean | optional |  |
| `value` | string | optional |  |
| `web` | boolean | optional |  |
| `window` | string | always | the window it is in (class name) |

`OcrInfo`

What OCR did for a snapshot

| field | type | present | meaning |
|---|---|---|---|
| `added` | integer | always | text elements added |
| `cached` | boolean | optional | the frame had been read already (an earlier snapshot of the same frame): nothing was read now |
| `error` | string | optional |  |
| `frame` | integer | always | the frame read (the frame ring's sequence number) |
| `ms` | integer | always | how long reading the frame took (also when the answer came from the cache of that frame) |
| `screen` | boolean | optional | the whole screen was read (snapshot ocr=true), else only views with no elements |
| `views` | [string] | optional | the views read: class and frame |

`Snapshot`

| field | type | present | meaning |
|---|---|---|---|
| `animating` | boolean | optional | an app was in the middle of an animation (a push, a sheet coming up) when it answered |
| `busy` | [string] | optional | processes on screen that did not answer in time (busy main thread) |
| `display` | string | optional | a two-screen phone: which screen is in use ("inner" unfolded, "outer" folded) |
| `elements` | [El] | always |  |
| `focus` | [number × 4] | optional | where the focus engine's focus is (tvOS: what the remote's select acts on), x, y, width, height |
| `front` | [string] | always | apps on screen (bundle ids), front-most first; SpringBoard means the home screen |
| `hidden` | [any] | optional | SnapOpts::full: interactive views VoiceOver cannot reach (simax `hidden`, with `app` and `pid` added) |
| `locked` | boolean | optional | the device is locked: the Lock Screen (Cover Sheet) is up and apps are behind it |
| `ms` | integer | always | how long the snapshot took |
| `ocr` | OcrInfo | optional | text read from the frame (OCR): which frame, how long it took, what was read |
| `overlay` | boolean | always | SpringBoard shows something over the apps (an alert, a banner, Control Center, the app switcher) |
| `phone` | string | always |  |
| `platform` | string | optional | ios, tvos, watchos, xros |
| `rev` | string | optional | a signature of what is on screen: the same elements in the same places give the same `rev`, so a caller can tell "did the screen change" without comparing two snapshots (see `Snapshot::signature`) |
| `rot` | integer | optional | the front app's interface orientation as a turn of the panel (0 portrait, 90, 180, 270): `screen` and points given to tap / swipe are in it |
| `schema` | 1 | always | the layout version of this JSON |
| `screen` | [number, number] | always | screen size in points (the interface orientation's) |
<!-- /fields -->

<!-- fields find -->
`find`

`x86sim find TARGET --json`: the elements a target matches, best first

| field | type | present | meaning |
|---|---|---|---|
| `elements` | [El] | always |  |
| `phone` | string | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`El`

One element on screen. Frames are in screen points (UIKit's, of the current interface orientation).

| field | type | present | meaning |
|---|---|---|---|
| `app` | string | always | the app (bundle id) whose process draws it |
| `container` | string | optional |  |
| `covered` | boolean | optional | under another app's window (iPadOS windowed apps / Stage Manager): not visible, a touch there hits that window |
| `empty` | boolean | optional | a table / collection view on screen that shows no cell (yet): its rows are usually still loading |
| `enabled` | boolean | optional |  |
| `focused` | boolean | optional |  |
| `frame` | [number × 4] | always | x, y, width, height |
| `frame_url` | string | optional | web content of an iframe: the frame's URL |
| `hint` | string | optional |  |
| `href` | string | optional |  |
| `id` | string | optional |  |
| `key` | string | optional | what stays the same while the object behind it may not (simax): a table / collection cell's index path ("<list>:<section>.<row>/<role><n>"), a DOM node's identity ("dom:<document tag>.<n>"); refs follow it |
| `label` | string | optional |  |
| `layer` | string | always | where it is: "app", "system" (SpringBoard over everything: alerts, banners, Control Center, app switcher), "window" (SpringBoard's chrome of iPadOS app windows: window controls, resize grabbers, the windows behind), "home" (home screen, dock, App Library), "status" (status bar) |
| `more` | any | optional | the inspector's extras (SnapOpts::full; simax `more`): language, custom actions, rotors, view / controller class, container path, text font / color / truncation (axinspect.rs, axaudit.rs) |
| `ocr` | boolean | optional | text read from the pixels (OCR: ocr.rs), not an accessibility element |
| `offscreen` | boolean | optional |  |
| `oid` | string | always | the process-local object (simax's oid): the same object keeps its ref |
| `pid` | integer | always |  |
| `ref` | string | always |  |
| `role` | string | always |  |
| `rot` | integer | optional | the interface orientation of its window as a turn of the panel (0, 90, 180, 270; hid::orientation_rot's convention): its frame is in that orientation's coordinates |
| `selected` | boolean | optional |  |
| `value` | string | optional |  |
| `web` | boolean | optional |  |
| `window` | string | always | the window it is in (class name) |
<!-- /fields -->

<!-- fields inspect -->
`inspect`

An element as JSON for the inspector panes: the El plus its properties and actions `x86sim ax-inspect TARGET --json`, MCP ax_inspect json=true: one element with what an inspector shows of it

| field | type | present | meaning |
|---|---|---|---|
| `actions` | [string] | always | the accessibility actions it takes (ax-action) |
| `app` | string | always | the app (bundle id) whose process draws it |
| `container` | string | optional |  |
| `covered` | boolean | optional | under another app's window (iPadOS windowed apps / Stage Manager): not visible, a touch there hits that window |
| `empty` | boolean | optional | a table / collection view on screen that shows no cell (yet): its rows are usually still loading |
| `enabled` | boolean | optional |  |
| `focused` | boolean | optional |  |
| `frame` | [number × 4] | always | x, y, width, height |
| `frame_url` | string | optional | web content of an iframe: the frame's URL |
| `hint` | string | optional |  |
| `href` | string | optional |  |
| `id` | string | optional |  |
| `key` | string | optional | what stays the same while the object behind it may not (simax): a table / collection cell's index path ("<list>:<section>.<row>/<role><n>"), a DOM node's identity ("dom:<document tag>.<n>"); refs follow it |
| `label` | string | optional |  |
| `layer` | string | always | where it is: "app", "system" (SpringBoard over everything: alerts, banners, Control Center, app switcher), "window" (SpringBoard's chrome of iPadOS app windows: window controls, resize grabbers, the windows behind), "home" (home screen, dock, App Library), "status" (status bar) |
| `more` | any | optional | the inspector's extras (SnapOpts::full; simax `more`): language, custom actions, rotors, view / controller class, container path, text font / color / truncation (axinspect.rs, axaudit.rs) |
| `ocr` | boolean | optional | text read from the pixels (OCR: ocr.rs), not an accessibility element |
| `offscreen` | boolean | optional |  |
| `oid` | string | always | the process-local object (simax's oid): the same object keeps its ref |
| `pid` | integer | always |  |
| `properties` | [[string, string]] | always | what an inspector lists of it, name and value, in its order |
| `ref` | string | always |  |
| `role` | string | always |  |
| `rot` | integer | optional | the interface orientation of its window as a turn of the panel (0, 90, 180, 270; hid::orientation_rot's convention): its frame is in that orientation's coordinates |
| `schema` | 1 | always | the layout version of this JSON |
| `selected` | boolean | optional |  |
| `value` | string | optional |  |
| `web` | boolean | optional |  |
| `window` | string | always | the window it is in (class name) |
<!-- /fields -->

<!-- fields audit -->
`audit`

`x86sim ax-audit --json`, MCP ax_audit: the accessibility audit of the screen

| field | type | present | meaning |
|---|---|---|---|
| `apps` | [string] | always | the apps audited (bundle ids) |
| `checked` | integer | always |  |
| `errors` | integer | always |  |
| `findings` | [Finding] | always |  |
| `infos` | integer | always |  |
| `ms` | integer | always |  |
| `notes` | [string] | optional |  |
| `phone` | string | always |  |
| `platform` | string | always |  |
| `rules` | [string] | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `screen` | [number, number] | always |  |
| `warnings` | integer | always |  |

`Finding`

| field | type | present | meaning |
|---|---|---|---|
| `app` | string | always |  |
| `class` | string | optional |  |
| `detail` | any | optional |  |
| `fix` | string | always |  |
| `frame` | [number × 4] | always | x, y, width, height in screen points |
| `label` | string | optional |  |
| `message` | string | always |  |
| `ref` | string | optional |  |
| `role` | string | always |  |
| `rule` | string | always |  |
| `severity` | string | always | error, warning or info |
<!-- /fields -->

<!-- fields app-state -->
`app-state`

`x86sim app-state --json`, MCP app_state: what the apps are doing

| field | type | present | meaning |
|---|---|---|---|
| `apps` | [AppState] | always | the app asked for, or every running app |
| `phone` | string | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`AppState`

| field | type | present | meaning |
|---|---|---|---|
| `bundle_id` | string | always |  |
| `installed` | boolean | always |  |
| `last_exit` | Exit | optional |  |
| `name` | string | optional |  |
| `processes` | [Proc] | optional |  |
| `running` | boolean | always |  |
| `system` | boolean | optional | not an installed app but a process of the system (SpringBoard, a daemon), found by its launchd label |

`Exit`

| field | type | present | meaning |
|---|---|---|---|
| `how` | string | always | "exit(3)", "SIGABRT", "SIGKILL" ... |
| `line` | string | always | launchd's line as it is |
| `reason` | string | optional | why it died, when that was recorded (an abort reason) |
| `when` | string | always | launchd's time of the line (the phone's clock) |

`Proc`

| field | type | present | meaning |
|---|---|---|---|
| `cpu_pct` | number | always | over the last fraction of a second |
| `host_pid` | integer | always | the Linux pid |
| `memory_mb` | number | always |  |
| `pid` | integer | always | the pid inside the phone (Darling's pid namespace) |
| `state` | string | always | foreground, background, suspended, running (no UI reader: not a UIKit process, or not yet) |
| `uptime_ms` | integer | always |  |
<!-- /fields -->

<!-- fields ps -->
`ps`

`x86sim ps --json`, MCP sim_processes: a phone's guest processes

| field | type | present | meaning |
|---|---|---|---|
| `phone` | string | always |  |
| `processes` | [GuestProc] | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `total` | integer | always | how many matched (MCP `limit` lists the first ones) |

`GuestProc`

| field | type | present | meaning |
|---|---|---|---|
| `bundle_id` | string | optional | an app's bundle id (from a UIKitApplication label) |
| `cpu_pct` | number | always |  |
| `host_pid` | integer | always | the Linux pid |
| `label` | string | optional | launchd's job label, when launchd started it (com.apple.SpringBoard, UIKitApplication:com.x.app[0x..][rb-legacy]) |
| `name` | string | always | the Mach-O's file name (SpringBoard, backboardd, an app's executable) |
| `path` | string | always | the program's path as the guest sees it |
| `pid` | integer | always | the pid inside the phone |
| `ppid` | integer | optional | the parent's pid inside the phone (none for launchd_sim) |
| `pss_mb` | number | always | proportional set size: shared pages split between the processes mapping them (what the phone really costs) |
| `rss_mb` | number | always |  |
| `state` | string | always | Linux's process state letter: R running, S sleeping, D disk wait, T stopped (suspended), Z zombie |
| `threads` | integer | always |  |
| `uptime_ms` | integer | always |  |
<!-- /fields -->

<!-- fields record -->
`record`

A recording's state (`x86sim record`, MCP sim_record_video action=start|stop|status)

| field | type | present | meaning |
|---|---|---|---|
| `bytes` | integer | optional | its size so far |
| `duration_ms` | integer | optional | how long it has recorded |
| `max_ms` | integer | optional | when it stops by itself |
| `note` | string | optional |  |
| `path` | string | optional | the .mp4 |
| `phone` | string | always |  |
| `pid` | integer | optional | the recorder's pid (start) |
| `recording` | boolean | always | the recorder is running |
| `schema` | 1 | always | the layout version of this JSON |
| `stopped` | boolean | optional | it ended: stop's answer |
<!-- /fields -->

<!-- fields gpu -->
`gpu`

`x86sim gpu --json`, MCP sim_gpu: the host's GPUs and the device's GPU

| field | type | present | meaning |
|---|---|---|---|
| `changed` | boolean | always | this call changed the setting |
| `gpu` | string or null | always | its GPU setting: auto, cpu or a GPU's id |
| `gpu_label` | string or null | always | that setting in words |
| `gpus` | [Gpu] | always | the host's Vulkan devices |
| `needs_restart` | boolean | always | changed while running: it applies at the next start |
| `phone` | string or null | always | the device (none: `gpu list` without one) |
| `renders_on` | string or null | always | the GPU it renders on now (running) |
| `running` | boolean | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Gpu`

A Vulkan device, as `mtlvk --list-gpus` lists it

| field | type | present | meaning |
|---|---|---|---|
| `auto` | boolean | always | what "auto" picks |
| `driver` | string | always |  |
| `id` | string | always | the setting's form: "<uuid>,<vendor>:<device>" |
| `index` | integer | always | in the loader's order (changes between boots; never stored) |
| `name` | string | always |  |
| `pci` | string | always |  |
| `type` | string | always | discrete \| integrated \| virtual \| cpu \| other |
| `usable` | boolean | always | above the Metal translator's floor (mtlvk can serve on it) |
| `uuid` | string | always |  |
<!-- /fields -->

<!-- fields translator -->
`translator`

`x86sim translator --json`, MCP sim_translator: a device's translator settings

| field | type | present | meaning |
|---|---|---|---|
| `changed` | boolean | always | this call changed them |
| `file` | string | always | <device>/translator.conf |
| `needs_restart` | boolean | always | the running boot predates per-device settings: the change applies after a restart |
| `phone` | string | always |  |
| `running` | boolean | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `settings` | [Setting] | always |  |

`Setting`

| field | type | present | meaning |
|---|---|---|---|
| `code_shaping` | boolean | always | may change translated code: that program runs without the shared pre-translated image |
| `key` | string | always | without the X86SIM_A64_ prefix (CODECACHE_MB) |
| `program` | string | always | a program's file name (SpringBoard, backboardd, an app's executable) or "*" for every program |
| `value` | string | always |  |
<!-- /fields -->

<!-- fields capture -->
`capture`

`x86sim capture --json`, MCP sim_capture: one bundle

| field | type | present | meaning |
|---|---|---|---|
| `capture` | Manifest | always | its capture.json |
| `dir` | string | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Manifest`

A capture bundle's capture.json

| field | type | present | meaning |
|---|---|---|---|
| `app` | string or null | always | the app captured (bundle id) |
| `errors` | {string: string} | always | the parts that failed, and why |
| `files` | object | always | what each part wrote (screenshot, accessibility, video, state, app_log, attached:NAME): its file and details |
| `label` | string or null | always |  |
| `model` | string | always |  |
| `note` | string or null | always |  |
| `os` | string | always |  |
| `phone` | string | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `time` | number | always | when (unix seconds) |
| `took_ms` | integer | always |  |
<!-- /fields -->

<!-- fields capture-index -->
`capture-index`

`x86sim capture index DIR --json`

| field | type | present | meaning |
|---|---|---|---|
| `captures` | integer | always | bundles in it |
| `dir` | string | always |  |
| `schema` | 1 | always | the layout version of this JSON |
<!-- /fields -->

<!-- fields capture-ring -->
`capture-ring`

`x86sim capture ring start|stop|status --json`, MCP sim_capture ring_*: a device's frame keeper

| field | type | present | meaning |
|---|---|---|---|
| `keeper` | Keeper | optional |  |
| `phone` | string | always |  |
| `running` | boolean | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `started` | boolean | optional | start: this call started it (false: one ran already) |
| `stopped` | boolean | optional | stop: this call stopped one |

`Keeper`

A frame keeper's state, as it answers it

| field | type | present | meaning |
|---|---|---|---|
| `fps` | number | always | frames a second it keeps |
| `frames` | integer | always | frames kept now |
| `kept_kb` | integer | always |  |
| `owners` | [integer] | always | the processes it runs for: it ends when they all have (none: until stopped) |
| `pid` | integer | always |  |
| `since` | number | always | when it started (unix seconds) |
| `span_ms` | integer | always | the time from the oldest kept frame to the newest |
| `window_ms` | integer | always | how much screen it keeps |
<!-- /fields -->

<!-- fields capture-dump -->
`capture-dump`

`x86sim capture ring dump --json`: the kept frames as a video, or (no ffmpeg) as JPEGs

| field | type | present | meaning |
|---|---|---|---|
| `bytes` | integer | optional |  |
| `distinct` | integer | optional | different frames among them (the video) |
| `duration_ms` | integer | optional |  |
| `frames` | integer | always | frames written |
| `frames_dir` | string | optional | the frames as JPEGs, named by their time, when no video could be made |
| `note` | string | optional |  |
| `path` | string | optional | the .mp4 |
| `schema` | 1 | always | the layout version of this JSON |
<!-- /fields -->

<!-- fields compare -->
`compare`

`x86sim compare --json`, MCP screen_compare: the screen (or an image) against a baseline PNG

| field | type | present | meaning |
|---|---|---|---|
| `baseline` | string | always |  |
| `changed` | integer | always |  |
| `changed_box` | [integer × 4] | optional | x, y, width, height around every changed pixel |
| `changed_pct` | number | always |  |
| `compared` | integer | always | pixels compared (not masked) |
| `diff` | string | optional |  |
| `height` | integer | always |  |
| `image` | string | always |  |
| `masks` | [MaskUsed] | always |  |
| `max_delta` | integer | always | largest per-channel difference seen in the compared pixels |
| `pass` | boolean | always |  |
| `phone` | string | optional | the device whose screen was compared (none: an image) |
| `reason` | string | optional | why it failed when not for changed pixels (different sizes) |
| `recorded` | boolean | optional | no baseline was there: the screen was saved as it (record_missing) |
| `schema` | 1 | always | the layout version of this JSON |
| `threshold` | string | always |  |
| `tolerance` | integer | always |  |
| `width` | integer | always |  |

`MaskUsed`

| field | type | present | meaning |
|---|---|---|---|
| `rect` | [integer × 4] | always | x, y, width, height in pixels |
| `source` | string | always |  |
<!-- /fields -->

<!-- fields documents -->
`documents`

`x86sim documents --json`, MCP sim_documents: list gives `host_dir` and `entries`, add `added`, remove `removed`

| field | type | present | meaning |
|---|---|---|---|
| `added` | [Entry] | optional |  |
| `entries` | [Entry] | optional |  |
| `host_dir` | string | optional | where it is on this host |
| `phone` | string | always |  |
| `removed` | Entry | optional |  |
| `schema` | 1 | always | the layout version of this JSON |
| `storage` | string | always | the storage's name in the Files app (On My iPhone, On My iPad ...) |

`Entry`

| field | type | present | meaning |
|---|---|---|---|
| `bytes` | integer | always |  |
| `folder` | boolean | always |  |
| `host_path` | string | always | the file on this machine |
| `path` | string | always | the path inside the storage, composed (as typed, as Files shows it) |
<!-- /fields -->

<!-- fields net-capture -->
`net-capture`

Turns capture on (with a body limit) or off for an app. On: the hook is loaded at the app's next launch, so `relaunch` restarts it now (its first requests are then in the log). Off: at once (requests go to the system's loader again; the loaded hook stays inert). `x86sim net capture APP on|off`, MCP net_capture on/off

| field | type | present | meaning |
|---|---|---|---|
| `app` | string | always |  |
| `body_limit` | integer | optional | on: the largest body kept, in bytes |
| `capture` | boolean | always | recording is on for it |
| `hooked` | boolean | optional | relaunched: its hook started (false: not within 15 s) |
| `note` | string | optional |  |
| `schema` | 1 | always | the layout version of this JSON |
<!-- /fields -->

<!-- fields net-log -->
`net-log`

`x86sim net log --json`, MCP net_log json=true: the recorded requests, oldest first

| field | type | present | meaning |
|---|---|---|---|
| `phone` | string | always |  |
| `requests` | [Entry] | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `total` | integer | always | how many matched (MCP `limit` lists the newest ones) |

`Entry`

One request (URLSession) or connection (other stacks)

| field | type | present | meaning |
|---|---|---|---|
| `app` | string | always |  |
| `duration_ms` | number or null | always |  |
| `error` | string or null | always |  |
| `id` | string | always | <pid>.<n> for a request, <pid>.c<n> for a connection |
| `kind` | string | always |  |
| `method` | string | always |  |
| `mock` | string or null | always |  |
| `pending` | boolean | always |  |
| `pid` | integer | always |  |
| `size` | integer or null | always | response body size (connections: bytes in) |
| `status` | integer or null | always | HTTP status; None while in flight or on a failure before a response |
| `ts` | number | always |  |
| `url` | string | always |  |
<!-- /fields -->

<!-- fields net-request -->
`net-request`

`x86sim net show ID`, MCP net_request: one request in full. Besides these fields, the record as the app's hook wrote it (docs/protocols/NET.md: headers both ways, bodies, timings)

| field | type | present | meaning |
|---|---|---|---|
| `app` | string | always |  |
| `id` | string | always |  |
| `kind` | string | always | request or connection |
| `pending` | boolean | optional | still in flight |
| `pid` | integer | always |  |
| `schema` | 1 | always | the layout version of this JSON |
<!-- /fields -->

<!-- fields device-delete -->
`device-delete`

`x86sim device delete --json`, MCP sim_delete

| field | type | present | meaning |
|---|---|---|---|
| `freed_bytes` | integer | always |  |
| `left` | [string] | optional | what could not go (the root-owned overlay work folder without `privileged`), with how to remove it |
| `phone` | string | always | the device deleted |
| `removed` | [string] | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `stopped` | boolean | always | it ran and was stopped first |
<!-- /fields -->

<!-- fields device-prune -->
`device-prune`

An angels folder of a runtime (crate::mksimdevice::angels_dir) and the device it was made for `x86sim device prune --json`: the LaunchAngels folders of deleted devices

| field | type | present | meaning |
|---|---|---|---|
| `dry_run` | boolean | always | --dry-run: listed, nothing removed |
| `removed` | [Angels] | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Angels`

| field | type | present | meaning |
|---|---|---|---|
| `owner` | string or null | always | the device folder its plists log to (None: no plist says) |
| `path` | string | always |  |
<!-- /fields -->

<!-- fields runtime-list -->
`runtime-list`

`x86sim runtime list --json`: the runtimes in Apple's catalogue

| field | type | present | meaning |
|---|---|---|---|
| `runtimes` | [Row] | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Row`

A runtime in Apple's catalogue

| field | type | present | meaning |
|---|---|---|---|
| `alt_of` | string | always | a build for particular devices: the general build it stands beside (iOS 27.2 24B91016s, the iPhone Duo's, beside 24B8117), from Apple's sdkToSimulatorMappings: the group's "preferred" build is the general one |
| `beta` | boolean | always | a beta or release candidate |
| `build` | string | always |  |
| `downloaded` | boolean | always |  |
| `gb` | number | always |  |
| `name` | string | always |  |
| `platform` | string | always |  |
| `version` | string | always |  |
<!-- /fields -->

<!-- fields runtime-plan -->
`runtime-plan`

`x86sim runtime delete --json` (with --dry-run, or without --yes): what deleting an installed version frees

| field | type | present | meaning |
|---|---|---|---|
| `aot_running` | integer or null | always | an AOT run on its cache dir is live (pid) |
| `blocker` | string or null | always | why it can't be deleted now (none: it can) |
| `build` | string | always |  |
| `caches` | [Item] | always | added by "Delete everything" |
| `caches_bytes` | integer | always |  |
| `devices` | [Device] | always | phones on this version |
| `dir` | string | always | its folder in runtimes/ |
| `downloading` | boolean | always | a download of this build is running |
| `kept` | [string] | always | what is kept although it looks related, and why |
| `label` | string | always |  |
| `runtime` | [Item] | always | "Delete the version only" |
| `runtime_bytes` | integer | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Device`

| field | type | present | meaning |
|---|---|---|---|
| `id` | string | always |  |
| `name` | string | always |  |
| `state` | string | always | "off" \| "starting" \| "running" \| "stopping" |

`Item`

| field | type | present | meaning |
|---|---|---|---|
| `bytes` | integer | always |  |
| `path` | string | always |  |
| `what` | string | always | what it is, for the confirmation ("runtime files", "pre-translated code", ...) |
<!-- /fields -->

<!-- fields runtime-deleted -->
`runtime-deleted`

`x86sim runtime delete --yes --json`: what was deleted

| field | type | present | meaning |
|---|---|---|---|
| `all` | boolean | always | its pre-translated code went too |
| `dir` | string | always | the folder in runtimes/ |
| `freed_bytes` | integer | always |  |
| `schema` | 1 | always | the layout version of this JSON |
<!-- /fields -->

<!-- fields limits -->
`limits`

`x86sim limits --json`: the host-wide limits and their use

| field | type | present | meaning |
|---|---|---|---|
| `can_boot` | boolean | always | a device may start now |
| `limits` | StatusLimits | always |  |
| `reasons` | [string] | always | why not |
| `schema` | 1 | always | the layout version of this JSON |
| `usage` | Usage | always |  |

`Slice`

| field | type | present | meaning |
|---|---|---|---|
| `memory_current` | integer or null | always |  |
| `memory_max` | integer or null | always |  |

`StatusLimits`

| field | type | present | meaning |
|---|---|---|---|
| `count_watches` | boolean | always |  |
| `device_swap` | boolean | always |  |
| `device_swap_why` | string | always |  |
| `max_devices` | integer | always |  |
| `max_load` | number | always |  |
| `min_free_mb` | integer | always |  |
| `settings` | {string: string} | always |  |
| `total_mem_max` | string | always |  |

`Usage`

| field | type | present | meaning |
|---|---|---|---|
| `devices` | integer | always |  |
| `load1` | number | always |  |
| `mem_available_mb` | integer | always |  |
| `nproc` | integer | always |  |
| `running` | [string] | always |  |
| `slice` | Slice | always | x86sim.slice's MemoryCurrent / MemoryMax (bytes), from systemd |
| `starting` | [string] | always |  |
| `watches` | [string] | always |  |
<!-- /fields -->

<!-- fields limits-check -->
`limits-check`

`x86sim limits check|gate --json`: may the device start

| field | type | present | meaning |
|---|---|---|---|
| `ok` | boolean | always |  |
| `reasons` | [string] | always | why not |
| `schema` | 1 | always | the layout version of this JSON |
<!-- /fields -->

<!-- fields limits-device -->
`limits-device`

`x86sim limits device NAME --json`: a device's own caps (empty: the host-wide default)

| field | type | present | meaning |
|---|---|---|---|
| `limits` | {string: string} | always | mem_max, cpu_quota, cpu_weight, io_max, io_iops |
| `phone` | string | always |  |
| `schema` | 1 | always | the layout version of this JSON |
<!-- /fields -->

<!-- fields pairs -->
`pairs`

`x86sim list pairs --json`, MCP sim_pairs: the watch / phone pairs

| field | type | present | meaning |
|---|---|---|---|
| `pairs` | [Info] | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Info`

A pair, plus the devices a restart is pending on

| field | type | present | meaning |
|---|---|---|---|
| `active` | boolean | always |  |
| `connected` | boolean | always |  |
| `pair` | string | always | the pair's UUID |
| `phone` | Side | always |  |
| `restart_pending` | [string] | always | running devices of the pair whose pairing changed since they booted (it applies at their restart) |
| `together` | boolean | always |  |
| `watch` | Side | always |  |

`Side`

One device of a pair, as tools show it

| field | type | present | meaning |
|---|---|---|---|
| `id` | string or null | always | its folder (device-a64-NAME), None when the device is gone |
| `name` | string | always |  |
| `udid` | string | always |  |
<!-- /fields -->

<!-- fields saved -->
`saved`

`x86sim saved list --json`, MCP sim_saved list: the saved device states

| field | type | present | meaning |
|---|---|---|---|
| `saved` | [Entry] | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Entry`

A saved state

| field | type | present | meaning |
|---|---|---|---|
| `created` | integer | always | unix seconds |
| `from` | string | always | the device's name, and its folder |
| `from_path` | string | always |  |
| `home_reached` | boolean | always | it had reached its home screen: its copies boot without the first boot's work |
| `id` | string | always | its folder name |
| `model` | string | always |  |
| `name` | string | always |  |
| `path` | string | always |  |
| `runtime` | string | always |  |
| `size_mb` | integer | optional |  |
<!-- /fields -->

<!-- fields env -->
`env`

`x86sim env --json`, MCP sim_env: what it did (or, dry run, would do)

| field | type | present | meaning |
|---|---|---|---|
| `failed` | integer | always |  |
| `ok` | boolean | always |  |
| `phone` | string | always |  |
| `restart_needed` | boolean | always |  |
| `restarted` | boolean | always |  |
| `running` | boolean | optional |  |
| `schema` | 1 | always | the layout version of this JSON |
| `steps` | [StepResult] | always |  |

`StepResult`

A step of the plan (--dry-run) or of its run

| field | type | present | meaning |
|---|---|---|---|
| `applies` | string | optional |  |
| `command` | string | optional | --dry-run: the command it would run |
| `error` | string | optional |  |
| `ok` | boolean | optional |  |
| `output` | string | optional |  |
| `setting` | string | always |  |
<!-- /fields -->

<!-- fields env-show -->
`env-show`

`x86sim env show --json`: the device's settings now, each as its command prints it

| field | type | present | meaning |
|---|---|---|---|
| `phone` | string | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `settings` | {string: Shown} | always | ui, locale, timezone, status_bar |

`Shown`: string or object
<!-- /fields -->

<!-- fields listapps -->
`listapps`

`x86sim listapps --json`: the installed apps

| field | type | present | meaning |
|---|---|---|---|
| `apps` | object | always | bundle id -> its record, Apple's keys as simctl listapps gives them (ApplicationType, CFBundleIdentifier, CFBundleDisplayName, CFBundleName, Path, GroupContainers ...) |
| `phone` | string | always |  |
| `schema` | 1 | always | the layout version of this JSON |
<!-- /fields -->
