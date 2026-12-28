# Third-party notices

GlassDrift is distributed under [GNU GPL version 3](LICENSE). The following components retain their upstream notices and licenses.

## Smooth

Smooth by fursonek and contributors is GPL-3.0-only. The Windows eligibility rules for layered click-through overlays and task-list exclusions in `src/apps.rs` were adapted from Smooth's [window enumeration code](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/crates/platform/src/wins.rs). The modified GlassDrift implementation keeps its own AppUserModelID and packaged-app matching. The [middle-click launch gesture](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/crates/shell/src/input.rs) is implemented using GlassDrift's own launcher. [Upstream license](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/LICENSE).

## Icons, fonts and optional content

- [Widget icon notices](assets/widget-icons/NOTICE.md) identify the pinned Lucide, Simple Icons and Lobe Icons sources. Their license files and applicable trademark notice ship with binaries. The product marks identify their respective services.
- GlassDrift's vector logo, generated Windows icon and animated SVG mascots are part of the GlassDrift project. Segoe UI Variable is provided by Windows and is used through the system font APIs.
- App icons shown on the dock are obtained locally from the installed apps and Windows Shell. Live window previews and any downloaded wallpapers remain on the device. Pixabay content retrieved by the optional gallery is subject to the [Pixabay Content License](https://pixabay.com/service/license-summary/).

## Build and runtime dependencies

`Cargo.lock` identifies exact crate versions. Binary packages contain a `licenses/` directory with upstream notices and declared licenses. The main linked crates use permissive licenses compatible with GPLv3. These include Apache-2.0, BSD-2-Clause, BSD-3-Clause, MIT, Zlib and Unicode-3.0. Release source archives include the locked crate sources.

The Windows installer uses Inno Setup 6.7.3, copyright Jordan Russell and Martijn Laan. Its license ships with the installer. [Inno Setup source and license](https://github.com/jrsoftware/issrc/tree/is-6_7_3).
