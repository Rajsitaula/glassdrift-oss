# Third-party notices

GlassDrift is distributed under [GNU GPL version 3](LICENSE). The following components retain their upstream notices and licenses.

## Smooth

Smooth by fursonek and contributors is GPL-3.0-only. GlassDrift adapts Windows eligibility rules for layered click-through overlays and task-list exclusions in `src/apps.rs` from Smooth's [window enumeration code](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/crates/platform/src/wins.rs), and dock overlap detection from its [window reachability code](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/crates/platform/src/wins.rs). The accent-insensitive fuzzy ranking in `src/window_search.rs` and web-search prefixes and address detection in `src/web_search.rs` are adapted from Smooth's [search implementation](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/crates/core/src/search.rs). The [middle-click launch gesture](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/crates/shell/src/input.rs) is implemented using GlassDrift's own launcher. GlassDrift has its own product identity, UI, and native rendering code. [Upstream license](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/LICENSE).

The Quick Toggles flyout follows the page structure of Smooth's [quick settings](https://github.com/fursonek/smooth/blob/main/crates/shell/src/views/quick.rs). The Wi-Fi, Bluetooth, sound, power and brightness code in `src/system_control/` is adapted from Smooth's [platform modules](https://github.com/fursonek/smooth/tree/main/crates/platform/src) under GPL-3.0-only. The accent colour maths in `src/accent.rs` is adapted from Smooth's [`shapes` crate](https://github.com/fursonek/smooth/blob/main/crates/shapes/src/color.rs), licensed MIT OR Apache-2.0.

The timed lyrics in `src/lyrics.rs` and the QR code encoder in `src/qr.rs` come from Smooth's [`core` crate](https://github.com/fursonek/smooth/tree/main/crates/core/src) under GPL-3.0-only. The window switcher in `src/switcher.rs` follows its [Alt+Tab](https://github.com/fursonek/smooth/blob/main/crates/shell/src/views/switcher.rs), with the grid layout adapted from it. Lyrics are served by [LRCLIB](https://lrclib.net). Badges and progress (`src/badges.rs`), the download and lock-key notices (`src/notices.rs`) and reading text from pictures (`src/ocr.rs`) follow Smooth's [platform modules](https://github.com/fursonek/smooth/tree/main/crates/platform/src).

Quick Access uses the [calculator parser from Smooth](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/crates/core/src/calc.rs) in `src/calculator.rs` under GPL-3.0-only.

## Icons, fonts and optional content

- Poppins by The Poppins Project Authors is bundled under the SIL Open Font License 1.1. Its license is in `assets/fonts/poppins/OFL.txt`; the app loads the three bundled upright weights into its own process and does not install them system-wide. [Google Fonts source](https://github.com/google/fonts/tree/main/ofl/poppins).
- [Widget icon notices](assets/widget-icons/NOTICE.md) identify the pinned Lucide, Simple Icons and Lobe Icons sources. Their license files and applicable trademark notice ship with binaries. The product marks identify their respective services.
- GlassDrift's vector logo, generated Windows icon and animated SVG mascots are part of the GlassDrift project. Segoe UI Variable is provided by Windows and is used through the system font APIs.
- App icons shown on the dock are obtained locally from the installed apps and Windows Shell. Live window previews and any downloaded wallpapers remain on the device. Pixabay content retrieved by the optional gallery is subject to the [Pixabay Content License](https://pixabay.com/service/license-summary/).

## Build and runtime dependencies

`Cargo.lock` identifies exact crate versions. Binary packages contain a `licenses/` directory with upstream notices and declared licenses. The main linked crates use permissive licenses compatible with GPLv3. These include Apache-2.0, BSD-2-Clause, BSD-3-Clause, MIT, Zlib and Unicode-3.0. Release source archives include the locked crate sources.

The Windows installer uses Inno Setup 6.7.3, copyright Jordan Russell and Martijn Laan. Its license ships with the installer. [Inno Setup source and license](https://github.com/jrsoftware/issrc/tree/is-6_7_3).

## lumbak

The calendar and now playing panels take their layout from [lumbak](https://github.com/Joansitoh/lumbak).

```
MIT License

Copyright (c) 2026 Joansitoh and lumbak contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## LiquidGlassWindows

The liquid glass optics (edge lens, colour fringe, rim light) in `src/glass.rs` follow [LiquidGlassWindows](https://github.com/pxlkeshi/LiquidGlassWindows), adapted to GlassDrift's drawing.

```
MIT License

Copyright (c) 2026 pxlkeshi

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
