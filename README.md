<p align="center"><img src="assets/widget-icons/glass/glassdrift.svg" width="66" alt=""></p>
<h1 align="center">GlassDrift</h1>
<p align="center">A liquid-glass dock and keyboard launcher for Windows 11.</p>
<p align="center">
  <a href="https://github.com/Rajsitaula/glassdrift-oss/releases/latest"><strong>Download for Windows</strong></a>
  · <a href="docs/RELEASING.md">Build from source</a>
  · <a href="CONTRIBUTING.md">Contribute</a>
</p>

<p align="center"><img src="docs/previews/dock-in-motion.gif" width="800" alt="GlassDrift dock icons lift on hover. A middle-click launches Calculator and its running indicator appears."></p>

## From search to dock

Press **Ctrl+Alt+Space**, type an app name, and press **Enter** to open it or **Ctrl+P** to pin it.

<p align="center"><img src="docs/previews/quick-access-in-motion.gif" width="680" alt="Quick Access searches for Calculator, selects the app, and pins it to the dock."></p>

- **Switch windows** by hovering over a running app and selecting its live preview.
- **Make it yours** with widgets, per-display docks, fullscreen auto-hide, and light, dark, and high-contrast appearance.
- **Keep the Windows taskbar** alongside GlassDrift. Use the GlassDrift tray icon to open settings or quit.

## Install on Windows 11

Run the **Windows x64 Setup** from the latest release, or extract the portable ZIP and open `glassdrift.exe`. Uninstall from **Settings → Apps → Installed apps**. The installer is unsigned.

To build the app, install [Rust](https://rustup.rs/) and Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK.

```powershell
cargo run --release --locked
cargo test --locked
```

## License and Smooth credits

GlassDrift is [GPLv3](LICENSE). Smooth by fursonek and contributors inspired middle-click launch and supplied the rules used to filter click-through overlays and windows removed from the Windows task list. The animations above were captured from GlassDrift. [Upstream sources and notices](THIRD_PARTY_NOTICES.md) · [Privacy](docs/PRIVACY.md)
