<p align="center">
  <img src="assets/icon-preview.png" width="112" height="112" alt="Hiddeit icon" />
</p>

<h1 align="center">Hiddeit</h1>

<p align="center">
  An ultra-lightweight Windows 11 taskbar hider written in Rust.<br />
  Keep your screen clean without fighting auto-hide on mouse hover.
</p>

<p align="center">
  <a href="https://github.com/J-Ciro/hiddeit/releases/latest"><strong>Download</strong></a> ·
  <a href="#features"><strong>Features</strong></a> ·
  <a href="#installation"><strong>Installation</strong></a> ·
  <a href="#build"><strong>Build</strong></a>
</p>

---

## Features

- **No accidental hover reveal** — The taskbar stays hidden until you press the `Win` key or focus the Start Menu, Search, Quick Settings, Task View, or tray overflow.
- **Scroll edge to reveal** — Optionally scroll at the bottom edge of your primary monitor to reveal the taskbar.
- **Quick toggle shortcut** — Enable/disable anytime with `Ctrl` + `Win` + `F11`.
- **Tiny footprint** — Single native Win32 `.exe` (~316 KB), ~1.6 MB private RAM, 0% idle CPU, 0% GPU.
- **Safe exit** — Always restores taskbar visibility when closing or signing out.
- **Explorer restart aware** — Restores the tray icon and taskbar state automatically if `explorer.exe` restarts.

## Installation

### Scoop

```pwsh
scoop bucket add hiddeit https://github.com/J-Ciro/hiddeit
scoop install hiddeit/hiddeit
```

### Manual

1. Download `hiddeit.exe` from the [latest release](https://github.com/J-Ciro/hiddeit/releases/latest).
2. Run it — no installer required. Right-click the tray icon to configure.

> [!TIP]
> To run at sign-in with support for elevated (admin) windows, create a Task Scheduler entry pointing to `hiddeit.exe` with **Run with highest privileges** enabled.

## Build

```pwsh
cargo build --release
```

The compiled executable will be available at `target\release\hiddeit.exe`.

## License

MIT — see [LICENSE](LICENSE).
