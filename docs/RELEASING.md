# Build and release

The release toolchain is pinned in `rust-toolchain.toml`. Install Visual Studio 2022 Build Tools with the x64 MSVC tools and Windows SDK 10.0.26100, PowerShell 7, and Inno Setup 6.7.3. Check the upstream [Inno Setup license](https://github.com/jrsoftware/issrc/blob/is-6_7_3/license.txt) before using the compiler.

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo check --locked --features composition-probe --example composition_probe
cargo test --locked
pwsh ./scripts/package.ps1 -Tag v0.4.1 -IncludeSource
```

The packaging script takes the release version from Cargo. It builds for `x86_64-pc-windows-msvc`, remaps local Rust paths, sets the reproducible-link flag and fixes ZIP entry order and timestamps. Use identical MSVC, SDK, Rust, PowerShell and Inno Setup versions when comparing builds. Windows installers can contain compiler-generated metadata, so compare the extracted executable and portable archive separately.

The release includes an installer, a portable ZIP, SHA-256 checksums and a corresponding-source ZIP with the exact locked crate sources. To build from a source ZIP, extract it and run `cargo build --release --locked --offline` with the pinned toolchain installed. A Git checkout uses crates.io. The source ZIP is built from the committed tree.

Use a `vX.Y.Z` tag matching Cargo.toml. GitHub Actions runs the checks, builds the installable and portable packages, validates the installer and publishes the release. The packages are unsigned unless a separate signing system is configured.
