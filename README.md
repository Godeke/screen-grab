# ScreenGrab

A fast, zero-bloat native Windows 11 screen capture, scrolling stitcher, annotation editor, and capture library written in **Rust**.

Built to replicate the core everyday workflow of classic Snagit without Electron/WebView overhead, background bloat, or sluggish UIs.

## Download & Install (Windows 10 / 11 x64)

Download the latest release from the [GitHub Releases](https://github.com/Godeke/screen-grab/releases) page:

- **Windows Installer (`ScreenGrab-Setup-<version>-x64.exe`)** — Per-user install (no admin required by default), Start Menu shortcut, optional Desktop shortcut, optional launch at Windows startup, and clean uninstall.
- **Portable (`ScreenGrab-Portable-<version>-x64.zip`)** — Extract and run `screen-grab.exe` directly with zero installation.

## Features

1. **Screen Clipping** — Capture any individual monitor (with full Per-Monitor DPI v2 support across multi-monitor setups) or all displays at once (`F` for active monitor, `A` for all displays).
2. **Window Clipping** — Snaps cleanly to exact DWM visual window bounds (excluding invisible Windows 11 drop shadows).
3. **Automatic Region Selection** — Uses Windows UI Automation + child HWND inspection with Z-order occlusion awareness to automatically highlight app bodies, panes, documents, lists, and toolbars as you hover.
4. **Drawn Rectangle Clipping** — Click and drag anywhere in the overlay to capture a box of any size, complete with live dimensions and a 4× pixel magnifier loupe.
5. **Delayed Capture** — Configurable countdown timer (`0s`, `2s`, `3s`, `5s`, `10s`) using a non-activating topmost pill (`WS_EX_NOACTIVATE`) so right-click menus, dropdowns, and tooltips stay open until capture fires.
6. **Instant Screen Freeze** — Captures the entire virtual desktop via Win32 `BitBlt` (`CAPTUREBLT`) before presenting the native fullscreen overlay, freezing live UIs, videos, and transient popups in place.
7. **Scrolling Region Capture & Auto-Stitching** — Automatically detects scrollable panes (web pages, editors, lists, documents) and shows a floating **`▼ Capture Scrolling Region (S)`** button right inside the overlay. Automatically scrolls, ignores moving scrollbars, preserves sticky headers/footers once, and stitches frames seamlessly into one tall image. Press `Esc` anytime to stop early and keep everything captured so far.
8. **Capture Editor** — GPU-accelerated Windows 11 Fluent annotation canvas (automatic Light/Dark system theme, native `Segoe UI Variable` typography, custom vector icons) with full session-lifetime Undo/Redo (including Crop), zoom/pan, and crisp anti-aliased export (`tiny-skia` + `ab_glyph`):
   - **Select / Move (`V`)**, **Arrow (`A`)**, **Box (`R`)**, **Oval (`E`)**, **Line (`L`)**, **Highlighter (`H`)**, **Freehand Pen (`P`)**, **Text (`T`)**, **Auto-Incrementing Step Badges (`N`)**, **Blur / Pixelate Redaction (`B`)**, and **Crop (`C`)**.
   - One-click **Copy (`Ctrl+C`)** (both `CF_DIB` and `PNG` formats) and **Save As (`Ctrl+S`)** (`PNG`, `JPEG`, `WebP`, `BMP`).
9. **Auto-Save Capture Library** — Every capture is saved immediately by default to `%LOCALAPPDATA%\ScreenGrab\Library` with non-destructive `.meta.json` annotations and cached thumbnails. Browse via the bottom Recent Captures filmstrip or the full searchable/filterable Library grid.

## Hotkeys

### Global (works anywhere in Windows)
- `Ctrl + Shift + X` — Start All-in-One capture
- `Ctrl + Shift + L` — Start Scrolling Region capture
- `PrintScreen` — Start All-in-One capture *(if not claimed by Windows Snipping Tool)*
- **System Tray Icon** — Right-click for instant capture modes, 3s delay, or to open the Editor/Library

### Inside the Frozen Capture Overlay
- **Click** — Capture highlighted auto-region / window / monitor
- **Click & Drag** — Draw a custom rectangle of any size
- **`▼ Capture Scrolling Region` button** or **`S`** — Start scrolling capture on the hovered region
- **`Tab`** — Cycle capture mode (`All-in-One` → `Window` → `Full Screen` → `Scrolling`)
- **`F`** — Immediately capture hovered monitor
- **`A`** — Immediately capture all monitors combined
- **`Esc`** or **Right-Click** — Cancel

## Build From Source

```powershell
cargo run --release
```

Build the Windows installer and portable ZIP locally (requires [Inno Setup 6](https://jrsoftware.org/isinfo.php) for the `.exe` installer):

```powershell
.\scripts\build-installer.ps1
```

Run unit tests:

```powershell
cargo test
```

## License

[MIT](LICENSE)
