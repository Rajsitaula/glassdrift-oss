# Architecture

GlassDrift is a Rust and Win32 desktop program. The UI thread owns the dock windows, Quick Access, native keyboard controls, Settings Studio and Windows message dispatch. A small worker pool handles window discovery, launcher queries and remote data. Media and system samples are collected off the UI thread.

| Area | Implementation |
| --- | --- |
| Shell | `apps.rs` discovers Start menu and packaged apps, resolves AppUserModelIDs, and groups windows. `ui.rs` coalesces window events and schedules scans. Process identity lookups are shared within a scan. |
| Dock | `dock.rs` renders premultiplied surfaces with GDI. `glass.rs` samples and refracts the desktop. Repaint and sampling timers slow or stop when there is no visible work. |
| Previews | `preview.rs` uses Windows DWM thumbnails. `tray.rs` provides an on-demand flyout over available Windows notification-area snapshots. |
| Displays | Each dock is positioned in the selected monitor's work area at its effective DPI. The application receives display, configuration and DPI change messages. |
| Lifecycle | A session mutex prevents duplicate instances. Startup and configuration are per-user. Explorer retains ownership of the taskbar and work area. GlassDrift re-adds its notification icon after Explorer restarts. |
| Settings | `settings.rs` validates and atomically saves profile data. Corrupt JSON falls back to defaults while retaining a copy. `credentials.rs` handles DPAPI-backed secrets. |

## Smooth comparison

| Area | Assessment |
| --- | --- |
| Window detection and running indicators | Adapted the layered-overlay and task-list exclusion checks from [Smooth’s window lister](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/crates/platform/src/wins.rs). Kept GlassDrift’s packaged app, shortcuts and running-indicator logic. GlassDrift caches process identity for the duration of each scan. |
| Launching and pinning | Adopted [middle-click launch](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/crates/shell/src/input.rs) and kept GlassDrift’s pin, reorder, shortcut and search workflows. App launch behavior depends on whether the target supports multiple instances. |
| Animations and previews | Smooth uses DirectComposition and a full window switcher. GlassDrift uses its existing dock animations, GDI-backed glass, and DWM hover previews. |
| Monitors and auto-hide | Smooth can show per-monitor windows and hide on overlap. GlassDrift uses its existing monitor selection and fullscreen detection, with effective DPI applied in both all-display and single-display modes. |
| Taskbar and tray | Smooth can replace Explorer’s taskbar, claim tray traffic and run a recovery process. GlassDrift uses a normal notification icon, an on-demand flyout and a floating overlay that leaves Explorer's work area intact. |
| Startup and shutdown | The per-user installer can add a sign-in shortcut. Upgrades use Windows Restart Manager. The application exits cleanly on session shutdown and relies on Windows to remove its windows when the process terminates. |
