<p align="center"><img src="assets/widget-icons/glass/glassdrift.svg" width="72" alt="GlassDrift"></p>
<h1 align="center">GlassDrift</h1>
<p align="center">A liquid-glass dock, widget shelf, and keyboard launcher for Windows 11.</p>
<p align="center">
  <a href="https://github.com/Rajsitaula/glassdrift-oss/releases/latest"><strong>Download for Windows</strong></a>
  · <a href="docs/RELEASING.md">Build from source</a>
  · <a href="CONTRIBUTING.md">Contribute</a>
</p>

<p align="center"><img src="docs/previews/dock-complete-in-motion.gif" width="100%" alt="Full-width GlassDrift dock with its custom icon, app launchers, System Monitor, AI Limits, music, weather, to-dos, search, battery, and date. The demo readings are synthetic."></p>

## Explore the widgets

The widget gallery below cycles through all **115 widgets in 13 categories**. Its values are explicitly labeled sample data and contain no account or device readings.

<p align="center"><img src="docs/previews/widgets-in-motion.gif" width="820" alt="Poppins-styled GlassDrift widget tiles cycle through all 13 categories using sample data for system usage, AI limits, weather, tasks, media, finance, and more."></p>

## Features

| Area | What GlassDrift does |
|---|---|
| Dock | Pins apps and widgets, shows running state and window previews, supports middle-click launch, app reordering, per-monitor layout, display selection, and fullscreen or overlap auto-hide. |
| Quick Access | Searches installed apps, actions, recent and indexed files, open windows, and clipboard text. `windows:` scopes to windows; `clips:` scopes to recent copied text. Press Enter on a clipboard item to paste it into the previous app. |
| Search tools | Calculator expressions and functions; direct web addresses; `yt`, `gh`, `wiki`, `maps`, `so`, and `crates` search prefixes. Web actions run only after you select them and press Enter. |
| Widget library | 115 removable widgets across AI, productivity, finance, system, media and audio, analytics, developer, online and mail, social, apps and files, weather, stocks, and clocks. |
| System and AI | System Monitor and AI Limits are pinned on a fresh install. Quick Toggles opens Windows Quick Settings for Wi-Fi, Bluetooth, sound, brightness, and power controls. AI limit widgets read supported local account data; provider-specific widgets are available in the library. |
| Media and daily tools | Now Playing, audio visualizers, timers, Pomodoro, stopwatch, to-do lists, notes, calendar, weather forecasts, and finance or developer metrics. |
| Look and feel | System, Light, and Dark appearance; Liquid, Frosted, and Solid glass; Poppins; reduced motion; high contrast; wallpaper picker; dock size, tint, opacity, and per-display controls. |
| Clipboard | Optional in-memory text history with sensitive clipboard opt-out support. Turn it off in Dock Settings to stop capture and clear the session list. History is not written to disk. |

The widget gallery uses synthetic sample values for previews. Runtime widgets show the readings and account data available on the user’s own device.

## Use Quick Access

Press **Ctrl+Alt+Space**, type an app name, and press **Enter** to open it or **Ctrl+P** to pin it. Press **Ctrl+Tab** to switch to open-window search. Type `2*(3+4)` to calculate, `clips:` to find copied text, or `yt lofi mix` to prepare a web search.

## Install on Windows 11

Run **Windows x64 Setup** from the latest release, or extract the portable ZIP and open `glassdrift.exe`. Uninstall from **Settings → Apps → Installed apps**. The installer is unsigned.

To build the app, install [Rust](https://rustup.rs/) and Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK.

```powershell
cargo run --release --locked
cargo test --locked
```

## Privacy and license

GlassDrift is [GPLv3](LICENSE). Clipboard history stays in memory, can be disabled in settings, and honors the standard Windows sensitive-content opt-out formats. Widget demo images use synthetic data. See [Privacy](docs/PRIVACY.md) and [third-party notices](THIRD_PARTY_NOTICES.md), including Smooth-derived code and the Poppins font license.
