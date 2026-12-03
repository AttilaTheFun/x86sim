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

<!-- fields phones -->
`phones`

`x86sim device list --json`, MCP phones_list / sim_status, `x86sim-aot sim status --json`: every device

| field | type | present | meaning |
|---|---|---|---|
| `limits` | Status or null | always | the host limits and their use |
| `phones` | [Summary] | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Slice`

| field | type | present | meaning |
|---|---|---|---|
| `memory_current` | integer or null | always |  |
| `memory_max` | integer or null | always |  |

`Status`

`x86sim limits --json`: the host-wide limits and their use

| field | type | present | meaning |
|---|---|---|---|
| `can_boot` | boolean | always | a device may start now |
| `limits` | StatusLimits | always |  |
| `reasons` | [string] | always | why not |
| `schema` | 1 | always | the layout version of this JSON |
| `usage` | Usage | always |  |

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

`Summary`

One device for tools: what the hub shows on a card.

| field | type | present | meaning |
|---|---|---|---|
| `backboardd` | boolean | optional | at home: its backboardd runs (Apple's launchd_sim restarts it at once when it dies); None: not checked |
| `cpu_pct` | number | always |  |
| `gpu_buffers` | string | optional | how its guest buffers reach the GPU: "Shared", "Shared (udmabuf)", "Copied (why)" (None: not known) |
| `gpu_id` | string | optional | its id ("<uuid>,<vendor>:<device>"), the GPU setting's form |
| `gpu_memory_mb` | number or null | always | the GPU helper it renders through (not in memory_mb: one helper may serve several phones) |
| `gpu_name` | string | optional | the GPU that helper renders on ("NVIDIA GeForce RTX 5090 · discrete", "CPU (llvmpipe)") |
| `gpu_shared_by` | integer or null | always | how many running phones share that helper |
| `gpu_short` | string | optional | that GPU in a word or two ("RTX 5090", "Radeon", "CPU") |
| `home` | boolean | always |  |
| `hung` | boolean | always | running, but SpringBoard has not answered for a while: the phone needs a restart |
| `hung_reason` | string | optional | why the last check failed (empty when it answered) |
| `id` | string | always | its folder (device-a64-NAME) |
| `input` | string | optional | at home: its input (health.rs): "ready", or what is wrong ("down: ...", "none: ..."); None: not checked |
| `installed` | boolean | always |  |
| `memory_mb` | number | always |  |
| `model` | string | always |  |
| `name` | string | always |  |
| `os` | string | always | its OS version |
| `path` | string | always |  |
| `processes` | integer | always |  |
| `responsive` | boolean or null | always | its SpringBoard answers (crate::liveness): None while not known (booting, or the shell never answered) |
| `state` | string | always | "off" \| "starting" \| "running" \| "stopping", or "unresponsive": running, but SpringBoard has not answered for a while (`hung`; sim_restart) |
| `unavailable` | string | optional | why the device can't boot on its runtime (Instance::unavailable) |
| `uptime_ms` | integer or null | always |  |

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

<!-- fields host-check -->
`host-check`

`x86sim check --json`, MCP host_check: can phones run on this host

| field | type | present | meaning |
|---|---|---|---|
| `checks` | [Item] | always |  |
| `limits` | Status | optional | the host limits and their use (crate::limits::status) |
| `phones` | [Phone] | always |  |
| `ready` | boolean | always | nothing failed: a phone can boot here |
| `schema` | 1 | always | the layout version of this JSON |

`Item`

| field | type | present | meaning |
|---|---|---|---|
| `detail` | string | always |  |
| `fix` | string | optional | what to do about it (empty when nothing) |
| `level` | Level | always |  |
| `name` | string | always |  |

`Level`: "ok" | "warn" | "fail"

`Phone`

| field | type | present | meaning |
|---|---|---|---|
| `detail` | string | always |  |
| `home` | boolean | always |  |
| `level` | Level | always |  |
| `model` | string | always |  |
| `name` | string | always |  |
| `os` | string | always | its OS version |
| `responsive` | boolean or null | always | SpringBoard answers (None: not known: not at home, or not asked yet) |
| `state` | string | always | off \| starting \| running \| stopping \| unresponsive |

`Slice`

| field | type | present | meaning |
|---|---|---|---|
| `memory_current` | integer or null | always |  |
| `memory_max` | integer or null | always |  |

`Status`

`x86sim limits --json`: the host-wide limits and their use

| field | type | present | meaning |
|---|---|---|---|
| `can_boot` | boolean | always | a device may start now |
| `limits` | StatusLimits | always |  |
| `reasons` | [string] | always | why not |
| `schema` | 1 | always | the layout version of this JSON |
| `usage` | Usage | always |  |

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

<!-- fields pool-status -->
`pool-status`

`x86sim pool status --json`, MCP pool_status

| field | type | present | meaning |
|---|---|---|---|
| `cost_mb` | number | always |  |
| `free` | integer | always |  |
| `free_pairs` | integer | always | members whose phone and paired watch are both free and ready (phone_take paired_watch) |
| `ksm` | Ksm | always |  |
| `limits` | Status | optional | the host limits and their use (crate::limits::status) |
| `mem_available_mb` | number | always |  |
| `members` | [MemberStatus] | always |  |
| `model` | string | always |  |
| `pool` | string | always |  |
| `reflink` | boolean | always |  |
| `room_for` | integer | always | phones that could still boot now (by available memory, the cost and the default reserve, and the host's device limit) |
| `schema` | 1 | always | the layout version of this JSON |
| `template` | string or null | always |  |
| `watch_model` | string | always | the members' paired watch model ("" = no watches) |

`Ksm`

`x86sim pool ksm --json`: the kernel's same-page merging, which pool devices opt in to

| field | type | present | meaning |
|---|---|---|---|
| `available` | boolean | always | /sys/kernel/mm/ksm exists |
| `enable` | [string] | always | the commands that turn it on (root), scanning at the boot rate |
| `idle` | [string] | always | the commands that slow it to idle_pages (root) |
| `idle_pages` | integer | always | the pages a scan once the pool's devices are up (X86SIM_KSM_IDLE_SCAN, default 100) |
| `pages_to_scan` | integer | always |  |
| `running` | boolean | always | /sys/kernel/mm/ksm/run == 1 |
| `saved_mb` | number | always | MB saved now (pages_sharing * page size) |
| `schema` | 1 | always | the layout version of this JSON |
| `sleep_millisecs` | integer | always |  |

`MemberStatus`

| field | type | present | meaning |
|---|---|---|---|
| `expires_in_ms` | integer or null | always | the time left on the lease |
| `holder` | string or null | always |  |
| `holder_pid` | integer or null | always |  |
| `hung` | boolean | always | running but its SpringBoard does not answer (it is restarted when free) |
| `id` | string | always |  |
| `memory_mb` | number | always |  |
| `note` | string | always |  |
| `phase` | string | always | off \| starting \| running \| stopping |
| `phone` | string | always |  |
| `ready` | boolean | always | booted, at its home screen and its SpringBoard answers |
| `reset` | string or null | always |  |
| `state` | string | always | free \| leased \| resetting |
| `watch` | WatchStatus | optional | its paired watch, if it has one |

`Slice`

| field | type | present | meaning |
|---|---|---|---|
| `memory_current` | integer or null | always |  |
| `memory_max` | integer or null | always |  |

`Status`

`x86sim limits --json`: the host-wide limits and their use

| field | type | present | meaning |
|---|---|---|---|
| `can_boot` | boolean | always | a device may start now |
| `limits` | StatusLimits | always |  |
| `reasons` | [string] | always | why not |
| `schema` | 1 | always | the layout version of this JSON |
| `usage` | Usage | always |  |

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

`WatchStatus`

| field | type | present | meaning |
|---|---|---|---|
| `id` | string | always |  |
| `memory_mb` | number | always |  |
| `phase` | string | always |  |
| `phone` | string | always |  |
| `ready` | boolean | always |  |
<!-- /fields -->

<!-- fields pool-take -->
`pool-take`

`x86sim pool take --json`, MCP phone_take: a leased device

| field | type | present | meaning |
|---|---|---|---|
| `expires` | integer | always | when the lease ends (unix seconds) |
| `id` | string | always |  |
| `path` | string | always |  |
| `phone` | string | always | the phone's name (as x86sim / MCP tools take it) |
| `reset` | string | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `ttl_ms` | integer | always |  |
| `watch` | string | optional | its paired watch's name (paired_watch), released and reset with it |
| `watch_id` | string | optional |  |
| `watch_path` | string | optional |  |
<!-- /fields -->

<!-- fields pool-up -->
`pool-up`

`x86sim pool up N --json`: the pool's devices at their home screen

| field | type | present | meaning |
|---|---|---|---|
| `pool` | string | always |  |
| `running` | [string] | always |  |
| `schema` | 1 | always | the layout version of this JSON |
<!-- /fields -->

<!-- fields pool-ksm -->
`pool-ksm`

`x86sim pool ksm --json`: the kernel's same-page merging, which pool devices opt in to

| field | type | present | meaning |
|---|---|---|---|
| `available` | boolean | always | /sys/kernel/mm/ksm exists |
| `enable` | [string] | always | the commands that turn it on (root), scanning at the boot rate |
| `idle` | [string] | always | the commands that slow it to idle_pages (root) |
| `idle_pages` | integer | always | the pages a scan once the pool's devices are up (X86SIM_KSM_IDLE_SCAN, default 100) |
| `pages_to_scan` | integer | always |  |
| `running` | boolean | always | /sys/kernel/mm/ksm/run == 1 |
| `saved_mb` | number | always | MB saved now (pages_sharing * page size) |
| `schema` | 1 | always | the layout version of this JSON |
| `sleep_millisecs` | integer | always |  |
<!-- /fields -->

<!-- fields dev-status -->
`dev-status`

`x86sim dev status --json`, MCP dev_status: the app toolchain's state

| field | type | present | meaning |
|---|---|---|---|
| `fork` | string | always | the omarchy-apple-dev checkout |
| `fork_version` | string | always | the fork's version (CHANGELOG's newest entry) and commit |
| `job` | Job or null | always |  |
| `mode` | string | always | install-toolchain.sh's mode (~/.config/omarchy-apple-dev/mode): full, no-xcode, or "" before the first run |
| `pieces` | [Piece] | always |  |
| `platforms` | [string] | always | SDK platforms (iPhoneSimulator, AppleTVSimulator, ...) |
| `ready_device` | boolean | always | device installs work (ready_sim's pieces with iPhoneOS, plus pymobiledevice3 and an xtool sign-in) |
| `ready_sim` | boolean | always | simulator builds work (Swift, current xtool, a current SDK with the simulator platforms) |
| `schema` | 1 | always | the layout version of this JSON |

`Job`

| field | type | present | meaning |
|---|---|---|---|
| `kind` | string | always | what runs: swift, toolchain, sdk, repair, verify, all |
| `last` | string | always | the last line (a download's progress included) |
| `log` | string | always |  |
| `pid` | integer | always |  |
| `progress` | number | always | 0..1 from the steps seen so far |
| `rc` | integer or null | always | the exit code once finished |
| `running` | boolean | always |  |
| `started` | integer | always |  |
| `step` | string | always | the installer's last "== N. step ==" heading |

`Piece`

| field | type | present | meaning |
|---|---|---|---|
| `detail` | string | always |  |
| `fix` | string | always | what to do (empty when nothing); `x86sim dev setup <piece>` when x86Sim can do it |
| `id` | string | always | fork, packages, swift, xtool, sdk, device |
| `state` | string | always | ok, missing, stale (installed, but not what the fork pins), warn (optional / partly there) |
| `title` | string | always |  |
<!-- /fields -->

<!-- fields dev-projects -->
`dev-projects`

`x86sim dev projects --json`: the recent app projects

| field | type | present | meaning |
|---|---|---|---|
| `projects` | [Project] | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Project`

| field | type | present | meaning |
|---|---|---|---|
| `app` | string or null | always | the last simulator build's .app, if any |
| `bundle_id` | string | always |  |
| `dir` | string | always |  |
| `kind` | string | always | The fork's tools/build-project detects it (its buildproject/detect.py has the rules): xtool (Package.swift + xtool.yml), dotnet (a net*-ios .csproj), flutter, expo / reactnative, rust (a cargo package), carthage / xcodegen / tuist / bazel, swiftpm (no xtool.yml), xcodeproj (an .xcodeproj / .xcworkspace), capacitor, cordova, nativescript, godot, unity (shell apps and engine exports) |
| `name` | string | always |  |
<!-- /fields -->

<!-- fields account -->
`account`

`x86sim account status --json`: the Apple Account sign-in

| field | type | present | meaning |
|---|---|---|---|
| `apple_id` | string | always |  |
| `downloads` | string | always | developer downloads: "ok", or why not |
| `expired` | boolean | always | Apple ended the sign-in (listDownloads' resultCode 1100): signing in again is the only way back, the password is never kept (with the password only while two-factor is still skipped: `trusted_until`) |
| `keyring` | boolean | always | a keyring is there to keep the password in |
| `name` | string | always |  |
| `renew` | string | always | what to do when (renewal) |
| `renew_error` | string | always | why the last renewal didn't work ("" when it did or none ran) |
| `renews` | boolean | always | renewal is on (the password is in the keyring) |
| `schema` | 1 | always | the layout version of this JSON |
| `session_ok` | boolean or null | always | the session still works with Apple (checked live when asked) |
| `signed_in` | boolean | always |  |
| `signed_in_on` | string | always |  |
| `signing` | string | always | signing (xtool): "ok: Apple ID, team T, until D", or why not |
| `store` | string | always | "keyring" / "file" |
| `trusted_until` | string | always | two-factor is skipped until (YYYY-MM-DD), "" when unknown |
<!-- /fields -->

<!-- fields devapp -->
`devapp`

`x86sim devapp convert|inspect --json`: what the input is, and the simulator .app made of it

| field | type | present | meaning |
|---|---|---|---|
| `app` | string | always | the .app to install (the input itself for a simulator .app) |
| `binaries` | [Binary] | always |  |
| `converted` | boolean | always | a device build was turned into a simulator one |
| `kind` | string | always | what the input was: "simulator app", "device app", "ipa", "xcarchive" |
| `notes` | [string] | always |  |
| `schema` | 1 | always | the layout version of this JSON |

`Binary`

What one Mach-O file is and what the conversion did to it.

| field | type | present | meaning |
|---|---|---|---|
| `changed` | boolean | always |  |
| `dropped_slices` | [string] | always | slices of a fat file other than arm64 that were dropped (armv7, arm64e, x86_64) |
| `encrypted` | boolean | always | FairPlay: cryptid != 0 |
| `entitlements` | boolean | always | has entitlements in its signature (kept) |
| `path` | string | always | path inside the bundle |
| `platform` | integer | always | platform before (LC_BUILD_VERSION / LC_VERSION_MIN_*), 0 = none recorded |
| `platform_name` | string | always |  |
<!-- /fields -->

<!-- fields aot-progress -->
`aot-progress`

An AOT build's progress (`x86sim-aot update --json`: one a line; also <cache>/progress.json)

| field | type | present | meaning |
|---|---|---|---|
| `blocks` | integer | always |  |
| `chunks_done` | integer | always |  |
| `chunks_skipped` | integer | always |  |
| `chunks_total` | integer | always |  |
| `current` | [string] | always |  |
| `elapsed_ms` | integer | always |  |
| `eta_ms` | integer or null | always |  |
| `failed` | [string] | always | AOT cache 1: chunks whose builder failed (left out of this image; the next update retries them) |
| `failed_reached` | [string] | optional | of `failed`, the chunks a builder was working on when it stopped (the others were never reached) |
| `failed_why` | {string: string} | optional | the error a builder reported for a failed chunk |
| `mb_written` | number | always |  |
| `message` | string | always |  |
| `pid` | integer | always |  |
| `pool_clash` | [string] | optional | chunks left out of this image because their constant pool clashed with another chunk's (rebuilt next) |
| `schema` | 1 | always | the layout version of this JSON |
| `state` | string | always | "idle" \| "planning" \| "building" \| "assembling" \| "done" \| "cancelled" \| "error" |
| `updated` | integer | always |  |
| `workers` | integer | always |  |
<!-- /fields -->

<!-- fields aot-translator -->
`aot-translator`

`x86sim-aot translator --json`: can the installed translator use this checkout's pre-translated images

| field | type | present | meaning |
|---|---|---|---|
| `behind` | string or null | always | it is older than the checkout's source (a note: it still uses its own images) |
| `codegen` | integer or null | always | its kCodegenVersion |
| `expected_key_scheme` | integer | always |  |
| `key_scheme` | integer or null | always | what it puts in a cache key, and what this program's images hold |
| `mismatch` | string or null | always | why not, with the fix |
| `path` | string | always | the translator library |
| `schema` | 1 | always | the layout version of this JSON |
| `usable` | boolean | always |  |
<!-- /fields -->

<!-- fields features -->
`features`

`x86sim-aot features list --json`, MCP features_list: a device's features

| field | type | present | meaning |
|---|---|---|---|
| `features` | [FeatureState] | always |  |
| `phone` | string | always |  |
| `preset` | string or null | always | the preset the features match (none: custom) |
| `schema` | 1 | always | the layout version of this JSON |

`FeatureState`

| field | type | present | meaning |
|---|---|---|---|
| `cost_mb` | integer | always |  |
| `default` | boolean | always |  |
| `desc` | string | always |  |
| `enabled` | boolean | always |  |
| `id` | string | always |  |
| `tech` | string | always |  |
| `title` | string | always |  |
| `when` | string | always |  |
<!-- /fields -->

<!-- fields setup-check -->
`setup-check`

`x86sim-aot setup check --json`: what the first-run setup still needs

| field | type | present | meaning |
|---|---|---|---|
| `checks` | [Check] | always |  |
| `data` | string | always | the checkout / data folder |
| `needed` | boolean | always | setup has something to do |
| `schema` | 1 | always | the layout version of this JSON |
| `version` | string | always | x86Sim's version |

`Check`

| field | type | present | meaning |
|---|---|---|---|
| `detail` | string | always |  |
| `fix` | string | always | what to do about it (empty when nothing) |
| `level` | Level | always |  |
| `name` | string | always |  |

`Level`: "ok" | "warn" | "fail"
<!-- /fields -->

<!-- fields aot-status -->
`aot-status`

`x86sim-aot status --json`: the pre-translated image of a runtime and its chunks

| field | type | present | meaning |
|---|---|---|---|
| `budget_mb` | integer | always |  |
| `cache_uuid` | string | always |  |
| `chunks` | [ChunkStatus] | always |  |
| `codegen` | integer | always | the installed translator's codegen version (and where it was read): keys and the image name follow it |
| `codegen_source` | CodegenSource | always |  |
| `coverage_low` | string | optional |  |
| `dropped` | integer | always |  |
| `failed` | integer | always | chunks whose build failed with their current key (left out until the key changes; not counted as stale) |
| `hot_blocks` | integer | always |  |
| `image` | string | always |  |
| `image_chunks` | integer | always | chunks in the image on disk (0: none), and a warning when that is far fewer than the plan wants |
| `image_current` | boolean | always | the image on disk was assembled from exactly the up-to-date chunks |
| `image_mb` | integer | always | MB of code in the image on disk (0: none) and what that leaves each process's code cache for its own code; room_low: under FULL_LIVE_ROOM_MB (busy apps continue in the overflow region; a full build trims the image) |
| `image_present` | boolean | always |  |
| `key_scheme` | integer | always |  |
| `missing` | integer | always |  |
| `process_room_mb` | integer | always |  |
| `room_low` | boolean | always |  |
| `schema` | 1 | always | the layout version of this JSON |
| `scope` | string | always |  |
| `stale` | integer | always |  |
| `total` | integer | always |  |
| `training_files` | integer | always |  |
| `translator_behind` | string | optional | the installed translator is older than the checkout's source (a note: it still uses its own images) |
| `translator_key_scheme` | integer or null | always | what the installed translator puts in a cache key (key::TranslatorFacts; None: not readable) and what this program's image and chunk names hold (key::KEY_SCHEME) |
| `translator_mismatch` | string | optional | the installed translator can't use the image this program names (image_current is false then): why, with the fix |
| `up_to_date` | integer | always |  |

`ChunkStatus`

| field | type | present | meaning |
|---|---|---|---|
| `blocks` | integer | always |  |
| `bytes` | integer | always |  |
| `feature` | string or null | always |  |
| `hot_blocks` | integer | always |  |
| `kind` | Kind | always |  |
| `name` | string | always |  |
| `reasons` | [string] | always |  |
| `slot_mb` | number | always |  |
| `state` | string | always | "up-to-date" \| "stale" \| "missing" \| "failed" (its build failed with this key: left out, translated live, retried when the key changes or by `update --only NAME --force`) |

`CodegenSource`: "Translator" or "Source" or "Builtin"

`Kind`: "Cache" or "Placed" or "App"
<!-- /fields -->
