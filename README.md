<p align="center"><img src="docs/previews/dock-complete-in-motion.gif" width="100%" alt="The GlassDrift dock with app launchers, system monitor, AI limits, music, weather, to-dos, search, battery, clock and date, showing synthetic readings"></p>
<h1 align="center">GlassDrift</h1>
<p align="center">A liquid-glass dock, widget shelf, quick settings and keyboard launcher for Windows 11.</p>
<p align="center">
  <a href="https://github.com/Rajsitaula/glassdrift-oss/releases/latest"><strong>Download for Windows</strong></a>
  · <a href="#what-it-does">What it does</a>
  · <a href="docs/RELEASING.md">Build from source</a>
  · <a href="CONTRIBUTING.md">Contribute</a>
</p>

GlassDrift is one native program written in Rust. No browser engine, no account, no telemetry.

> The pictures on this page are drawn by GlassDrift's own renderer with sample readings, so they show no real account, network or device.

## What it does

### The dock

Pins apps and widgets, shows which apps are running with live window previews, and lets you drag to reorder. Middle-click opens a new window. It can follow a chosen display or appear on all of them, and can hide itself in full-screen apps or when a window covers it. The time, date, weather and battery sit at the right end.

### Quick settings

<p align="center"><img src="docs/previews/quick-settings.gif" width="380" alt="GlassDrift quick settings cycling through the main page, Wi-Fi, Bluetooth, sound and power"></p>

Click the **Quick Toggles** widget to open GlassDrift's own panel above the dock. On the wider tile, the Wi-Fi and Bluetooth icons switch the radio and their arrows open the matching page.

- **Wi-Fi:** switch it, see networks, join one with a password, disconnect.
- **Bluetooth:** switch it, see paired devices and their battery.
- **Sound:** volume, mute, choose the output, and set the volume of each app.
- **Brightness:** laptop panels and monitors that accept it.
- **Power:** battery, power mode and power plan.
- **Shortcuts:** dark mode, screenshot and lock. Night light, Focus, Hotspot, Airplane mode, Cast and Accessibility open their Windows settings page.

### Search

<p align="center"><img src="docs/previews/search.gif" width="520" alt="A search bar that opens into results as you type: apps, then a calculation"></p>

Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Space</kbd>, or click the dock's search button, and a single bar opens in the middle of the screen. Nothing is listed until you type. It finds apps, actions, indexed files, open windows and clipboard text. The four buttons browse apps, recent files, open windows and copied text (<kbd>Ctrl</kbd>+<kbd>1</kbd> to <kbd>4</kbd>).

| Type | To |
|---|---|
| `2*(3+4)` | calculate |
| `apps:` | browse apps |
| `files:` | recent and indexed files |
| `windows:` | search open windows |
| `clips:` | find copied text and paste it into the previous app |
| `yt` `gh` `wiki` `maps` `so` `crates` | search that site |
| a web address | open it |

### Themes

<p align="center"><img src="docs/previews/themes.gif" width="100%" alt="The settings window in several accent colours, dark and light"></p>

The accent colour follows your wallpaper, follows Windows, or is one you pick, and every surface takes its hue. Choose System, Light or Dark, and Liquid, Frosted or Solid glass. Dock size, glass opacity and tint are adjustable, with reduced motion and high contrast options.

### Widgets

<p align="center"><img src="docs/previews/widgets-in-motion.gif" width="820" alt="GlassDrift widget tiles cycling through all categories with sample data"></p>

115 widgets in 13 categories: AI limits, productivity, finance, system, media and audio, analytics, developer, online and mail, social, apps and files, weather, stocks and clocks. System Monitor and AI Limits are pinned on a fresh install.

### Media, clipboard and daily tools

Now Playing with audio visualizers, timers, Pomodoro, stopwatch, to-dos, notes and calendar. Clipboard history is optional, stays in memory, is never written to disk, and leaves out content that apps mark as sensitive.

## Keys

| Keys | |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Space</kbd> | search (changeable in settings) |
| <kbd>Enter</kbd> | open the selected result |
| <kbd>Ctrl</kbd>+<kbd>1</kbd> to <kbd>4</kbd> | browse apps, files, windows, clipboard |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> | pin the selected app |
| <kbd>Ctrl</kbd>+<kbd>Tab</kbd> | switch between apps and open windows |
| <kbd>Esc</kbd> | go back or close |
| middle click on an app | new window |
| right click | menu |

## Install on Windows 11

Run **Windows x64 Setup** from the [latest release](https://github.com/Rajsitaula/glassdrift-oss/releases/latest), or extract the portable ZIP and open `glassdrift.exe`. Uninstall from **Settings → Apps → Installed apps**. The installer is unsigned, so Windows may warn about it.

To build it, install [Rust](https://rustup.rs/) and Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK.

```powershell
cargo run --release --locked
cargo test --locked
```

To rebuild the GIFs on this page (needs Python):

```powershell
$env:GLASSDRIFT_PREVIEWS = "$PWD\target\previews"; New-Item -ItemType Directory -Force $env:GLASSDRIFT_PREVIEWS; cargo test render_readme -- --ignored --test-threads=1; python scripts/readme-gifs.py
```

## Known limits

- Windows shows the Wi-Fi network list to desktop apps only with location access allowed.
- Networks that need a company sign-in (802.1X) are joined through Windows settings.
- GlassDrift does not replace the Start menu, Alt+Tab or notifications.

## Privacy and license

GlassDrift is [GPLv3](LICENSE). See [Privacy](docs/PRIVACY.md) and [third-party notices](THIRD_PARTY_NOTICES.md), including code adapted from [Smooth](https://github.com/fursonek/smooth) and the Poppins font license.
