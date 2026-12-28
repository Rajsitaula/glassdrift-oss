# Windows release checks

Use a Windows 11 desktop with Explorer running. Close any existing GlassDrift session before the installer check.

The 0.1.0 baseline passed on Windows 11 Pro build 26300 with three 100% DPI displays. The mixed-DPI layout tests cover 100%, 125%, and 150% scaling. Live tests checked duplicate launch, stable Explorer work areas through a forced exit, and per-user install, reinstall, and uninstall. An idle sample across 12 seconds measured about 0.03% of total CPU capacity and a 57.5 MiB working set with desktop sampling disabled. This single sample is not a cross-device benchmark.

- Start a build and confirm a second launch exits. Quit from the tray, then restart the app.
- Open Quick Access with Ctrl+Alt+Space. Search for Notepad, navigate with the arrow keys and open it. Pin it, close and reopen the dock, then unpin it.
- Open two windows of the same app and check running and focused indicators, hover thumbnails, click switching and middle-click launch.
- Enable all-screen mode with mixed DPI and check placement, input and launcher alignment on each screen. Repeat for individual-display mode and after a display is disconnected.
- Maximize or fullscreen a window and move the pointer to its bottom edge. Check that the dock reveals on the intended display and that the Windows taskbar remains available after quitting or ending the GlassDrift process.
- Toggle Windows app appearance, high contrast and reduced motion. Check contrast in the launcher, calendar and Settings Studio.
- Install the per-user build, reinstall and uninstall. Check that the files and startup shortcut are removed and user settings remain available for a later install.
