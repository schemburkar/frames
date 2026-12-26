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
