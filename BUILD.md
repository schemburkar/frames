# Building Frames

## Prerequisites

- Windows 11 x64
- Rust stable with the x86_64-pc-windows-msvc toolchain
- Visual Studio Build Tools with Desktop development with C++ and a Windows SDK

Run these commands in PowerShell from the repository root.

```powershell
cargo build --release --locked
& .\target\release\frames.exe
```

To open a specific file directly, pass its quoted path to the executable. Windows image and video codec availability affects format support at runtime. HDR photo output requires a compatible monitor with Windows HDR enabled.

## Checks

```powershell
cargo fmt --check
cargo test --release --locked
```

See the [README](README.md#integration-checks) for optional local photo and video checks. Test media and build outputs stay out of version control.

## Installer and release files

Use PowerShell 7, the .NET 10 SDK and the Windows build tools listed above. Install the pinned WiX tool once from the repository root.

```powershell
dotnet tool install wix --version 4.0.6 --tool-path target/wix --allow-roll-forward
.\packaging\Release.ps1
```

The script targets x86_64-pc-windows-msvc with the static CRT, remaps local paths, builds a release executable and packages it in a per-user MSI. Both downloads, third-party notices and checksums go into `target/dist/<version>`. Keep the WiX debug database local. The script does not sign or publish files.

For development installs without MSI, close the installed copy before using `Register-Frames.ps1`. It registers a local release build under the same per-user installation path. Use one installation method at a time.
