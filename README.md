<img src="assets/widget-icons/glass/glassdrift.svg" width="72" alt="GlassDrift logo">

# GlassDrift

A native Windows 11 dock with liquid glass, live window previews and a keyboard-first launcher.

[Download for Windows](https://github.com/Rajsitaula/glassdrift-oss/releases/latest) · [Build and release guide](docs/RELEASING.md) · [Contributing](CONTRIBUTING.md)

![GlassDrift dock running on Windows 11](docs/screenshots/dock.png)

<details>
<summary>Quick Access preview</summary>

<img src="docs/screenshots/quick-access.png" width="420" alt="Quick Access launcher running on Windows 11">
</details>

- Pin and reorder apps, folders and widgets. See running apps and switch between their windows from live previews.
- Press **Ctrl+Alt+Space** for Quick Access. Search apps, system actions, recent files and Windows Search.
- Use one display or every display. Enable fullscreen auto-hide to reveal the dock when you touch the bottom edge.
- Follow the Windows app theme. Use the Settings Studio to tune opacity, scale, reduced motion and high contrast.
- Add media controls, a calendar, system metrics, timers and optional network-connected widgets.

## Install

Download and run **GlassDrift-0.1.0-Windows-x64-Setup.exe**. Alternatively, extract the portable ZIP and run `glassdrift.exe`. GlassDrift needs Windows 11 and has been tested on x64. The unsigned first release can trigger Microsoft SmartScreen.

Use the notification-area icon to open Quick Access, open Settings or quit. Uninstall from **Settings → Apps → Installed apps**. GlassDrift runs alongside the Windows taskbar.

## Build

Install [Rust](https://rustup.rs/) and Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK. From the project directory:

```powershell
cargo run --release --locked
cargo test --locked
```

GlassDrift is licensed under [GPLv3](LICENSE). It incorporates selected window-detection behavior from Smooth by fursonek and contributors. [Upstream credits and asset licenses](THIRD_PARTY_NOTICES.md) · [Privacy](docs/PRIVACY.md)
