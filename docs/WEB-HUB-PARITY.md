# Desktop GUI → web hub: feature comparison

The desktop launcher (`tools/launcher/gui`, egui/eframe, about 11k lines) is removed. The web hub (`x86sim-serve`,
`tools/launcher/core/src/share`) is the only GUI. This table lists every desktop feature and its state in the web hub
before the port (**before**), and after it (**after**). It is the checklist of the change that drops the GUI.

has = the same feature, partial = some of it, missing = not there. "core" names the shared code both call.

## Pages and navigation

| Desktop (file) | Feature | Before | After |
|---|---|---|---|
| main.rs | Sidebar: Devices, Versions, Pre-translate, Settings, Setup, Develop | missing (Devices and one phone only) | has: sidebar with the same six pages |
| main.rs | Running summary in the sidebar (n running · memory) | partial (page header) | has |
| main.rs | Toasts | has | has (coss Toast) |
| main.rs | `?` key overlay | missing | has |
| main.rs | Keys 1–6 (pages), n (add device), q (quit) | missing | has (1–6, n, ?); q dropped: closing the window is the window manager's |
| main.rs | Quit confirm while devices run / work runs | missing | dropped: the hub is a service, phones keep running |
| main.rs | `X86SIM_LAUNCHER_VIEW` / `X86SIM_LAUNCHER_OPEN` (start on a page, open folds) | missing | has: `x86sim open [page|phone]` and URL hash |
| main.rs | First boot stall: restart once | missing | has (server side, `bootwatch`) |
| main.rs | Automatic pre-translate update after a device stops / every 30 min | missing | has (server side) |
| main.rs, theme.rs | Title bar, window decorations, Hyprland detection | n/a | dropped (app window) |
| theme.rs | Appearance: System / Dark / Light | partial (look button) | has (Settings › Appearance + header) |
| omarchy.rs, share/theme.rs | Follow the Omarchy desktop theme | has | dropped (user decision) |

## Devices page (home.rs)

| Feature | Before | After |
|---|---|---|
| Cards with live screens, state, memory, CPU, GPU | has | has |
| Grid / list, search, device-type filter, sort | has | has |
| Start / Stop / Open | has | has |
| Add device: model, version, name; download a missing version from the dialog | missing | has |
| Live previews off / card size (hub settings) | missing | has |
| Open a device when it starts (hub setting) | missing | has |
| Keyboard cursor (h/j/k/l, Enter, s, r, o, F2, Delete) | missing | has (arrows/hjkl, Enter, s, r, F2, Delete) |
| "Settings changed: restart to apply" badge | partial (phone page) | has |
| Downloading / waiting-for-download state on a card | missing | has |

## Device page (phone.rs, viewer.rs, duo3d.rs, remote.rs)

| Feature | Before | After |
|---|---|---|
| Screen with touch, multi-touch (Alt/Shift drag), wheel, keys, paste | has | has |
| Hardware buttons by platform (Home/Lock/Vol/Siri/Action/App Switcher; crown; TV) | has | has |
| Rotate, shake, iPad pointer capture, watch hand gestures | has | has |
| Two-screen phone hinge panel, 3D Duo model | has | has |
| Siri Remote pad (tvOS) | has | has |
| Paired device beside the screen | has | has |
| Screenshot to a file | has (download) | has |
| Screenshot with marks | has | has |
| Record the screen | has (browser recording) | has |
| Sound, volume, microphone | has (browser only) | has |
| Overview tiles (memory, CPU, up for, GPU helper, buffers) | has | has |
| Features (presets, per feature, restart to apply) | has | has |
| Logs (sources, filter, pause, copy, save, clear) | has | has |
| Performance (processes) | has | has |
| CPU profile 5 s | has | has |
| Simulate (appearance, text size, contrast, keyboard, fidelity) | has | has |
| Simulate: Clone…, Erase… | missing | has |
| Hardware keyboard toggle (Connect Hardware Keyboard) | has | has |
| Advanced › GPU (auto / cpu / device) | has | has |
| Advanced › Memory cap (`X86SIM_MEM_MAX`) | missing | has |
| Advanced › Extra environment (A64_ENV) | missing | has |
| Advanced › Metal on/off (`X86SIM_METAL`), screen scaling, share the GPU helper | missing | has |
| Advanced › facts (UDID, model id, runtime, prefix, frame ring, disk use) | missing | has |
| Rename… | missing | has |
| Remove device… (with size freed) | missing | has |
| Open in own window | missing | has (`window.open` app window) |
| Pre-translate this version (link to the page) | missing | has |
| Accessibility Inspector (axinspect_ui.rs) | has | has |
| Network capture and mocks (net_ui.rs) | has | has |
| Web Inspector, share links (extras.rs) | has | has |
| Pairing: pair / unpair / make active / together / restart to apply (pairs_ui.rs) | has | has |

## Versions page (global.rs ios_page, rtdelete_ui.rs)

| Feature | Before | After |
|---|---|---|
| Installed versions with build and device count | missing | has |
| Download from Apple's catalogue, show betas, check for updates | missing | has |
| Download progress, cancel, resume, discard partial | missing | has |
| Delete a version (version only / everything, stop devices first) | missing | has (core `rtdelete`) |
| Pre-translate a version (link) | missing | has |

## Pre-translate page (global.rs aot_page)

| Feature | Before | After |
|---|---|---|
| Version, apps from (device), status | missing | has |
| Start / Continue / Update / Finish / Redo all / Cancel | missing | has |
| Options: how much (Common/More/Everything), CPU cores, automatic, skip turned-off features | missing | has |
| Parts list with filter and search | missing | has |
| Last run summary, progress | missing | has |

## Settings page (global.rs settings_page, account_ui.rs, updater.rs, share.rs)

| Feature | Before | After |
|---|---|---|
| Hub: appearance, live previews, open on start, card size | missing | has |
| This computer: GPU helpers running, disk use (measure) | missing | has |
| Apple Account: sign in (Apple ID, password), 2FA (trusted device code, SMS), sign out, check, xtool signing | missing | has (local browser only) |
| Updates: version, channel (stable / pre-release), check, download, restart into the new version | missing | has |
| Share: web server on/off, tunnels (Tailscale, Funnel, Cloudflare), links | partial (Share dialog) | has |
| Resource limits (branch t3/resource-limits) | n/a | lands in the web hub only |

## Setup page (setup.rs)

| Feature | Before | After |
|---|---|---|
| Checks (host programs, Darling mode) | missing | has |
| Install Darling (pkexec) | missing | has |
| Get iOS (download, or a runtime folder already on disk) | missing | has |
| Pre-translate step | missing | has |
| App menu entry add / remove | missing | has |
| Add the first device | missing | has |
| Skip setup | missing | has |

## Develop page (develop.rs)

| Feature | Before | After |
|---|---|---|
| Toolchain rows (Swift, SDK from Xcode .xip, Swift Build, CocoaPods) with Install / Update / Repair / Verify | missing | has |
| Download Xcode (needs Apple Account) | missing | has |
| Live setup log, cancel | missing | has |
| Copy command | missing | has |

## Pool (pool.rs)

| Feature | Before | After |
|---|---|---|
| Pools list: devices, held / free, start / stop, release, watches | missing | has |
| Drop an .app/.ipa/.xcarchive to install | missing | has (file upload) |

## Opening the app

| Feature | Before | After |
|---|---|---|
| Desktop entry and icon (`install-desktop`) | GUI binary | `x86sim-serve install-desktop`, entry opens the app window |
| `x86sim.AppImage` with no command opens the GUI | GUI binary | opens the hub in an app window |
| Every key reaches the phone (Ctrl+W, Ctrl+T, F11 …) | GUI window | app window (`--app`), see the latency/keys report |
</content>
</invoke>
