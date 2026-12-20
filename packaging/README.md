# Desktop packages

Run `cargo build --release --workspace --locked` at the repository root. The packaging script uses Python 3, the compiled `asset-gen` program and the workspace version reported by Cargo. It stages files in a fresh temporary directory, then places finished packages under `target/packages`. Use `--dist` to choose another output directory.

## Linux x86-64

Run `python3 packaging/package.py linux` with `curl`, `desktop-file-validate` and `tar` installed. The script downloads a pinned [appimagetool release](https://github.com/AppImage/appimagetool/releases/tag/1.9.1) and [Type 2 runtime](https://github.com/AppImage/type2-runtime/releases/tag/20251108) and checks both SHA-256 digests before execution. Builds inherit the host's libc requirements. CI uses Ubuntu 22.04.

The tarball contains `omt` and `omt-gui` inside one directory. The AppImage launches the GUI by default. To use the CLI, run

```sh
chmod +x OmniMCTools-linux-x86_64.AppImage
./OmniMCTools-linux-x86_64.AppImage --cli roadmap --next
```

On a system without FUSE, pass `--appimage-extract-and-run` before the application arguments. The build tests both the extracted tarball and the AppImage CLI.

## Windows x64

Install NSIS 3 and run `python packaging/package.py windows`. The portable ZIP and the installer contain identical binaries, application icon and documentation. The installer writes to `%LOCALAPPDATA%\Programs\OmniMCTools`, adds a Start menu shortcut and registers a per-user uninstall entry. It leaves PATH unchanged. The workflow checks file hashes after silent installation, runs the installed CLI and tests uninstallation.

## macOS

The release workflow builds both Apple silicon and Intel targets, joins the executables with `lipo`, then runs

```sh
python3 packaging/package.py macos --bin-dir universal \
  --asset-gen target/aarch64-apple-darwin/release/asset-gen
```

The ZIP contains a directly usable `OmniMCTools.app` directory and the standalone `omt` CLI. The macOS job validates the plist and both architectures, signs nested code and the bundle ad hoc, then verifies the extracted ZIP. Developer ID signing and notarization remain separate release work. Gatekeeper may block downloaded builds.

Manual workflow dispatch creates artifacts only. A push of a `v*` tag also publishes the five archives and installers with checksums.
