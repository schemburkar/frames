# Build both Windows x64 downloads from one locked release build.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$env:CARGO_ENCODED_RUSTFLAGS = "-Ctarget-feature=+crt-static$([char]31)--remap-path-prefix=$HOME=/build/home$([char]31)--remap-path-prefix=$PWD=/build/frames"
cargo build --release --locked --target x86_64-pc-windows-msvc --target-dir target/dist-build
if ($LASTEXITCODE) { throw 'Cargo build failed' }
$packages = (cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json).packages
if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
$version = ($packages | Where-Object name -eq frames).version
$out = "target/dist/$version"
[void](New-Item -ItemType Directory -Force -Path $out)
$exe = "$out/Frames-$version-x64.exe"
$msi = "$out/Frames-$version-x64.msi"
$notices = "$out/ThirdPartyNotices.txt"
Copy-Item -LiteralPath target/dist-build/x86_64-pc-windows-msvc/release/frames.exe -Destination $exe
$apache = $null
$lines = foreach ($p in $packages) {
    $dir = Split-Path $p.manifest_path
    "$($p.name) $($p.version)    $($p.license)"
    if ($p.license -match 'Apache-2.0') {
        if (!$apache -and (Test-Path "$dir/LICENSE-APACHE")) {
            $apache = Get-Content -Raw "$dir/LICENSE-APACHE"
        }
        if (Test-Path "$dir/NOTICE") { Get-Content -Raw "$dir/NOTICE" }
        if (Test-Path "$dir/LICENSE-UNICODE") { Get-Content -Raw "$dir/LICENSE-UNICODE" }
    } elseif ($p.license -eq 'MIT') {
        Get-Content -Raw (Get-ChildItem -LiteralPath $dir -File -Filter 'LICENSE*' | Select-Object -First 1).FullName
    } else { throw "Review license for $($p.name)" }
}
if (!$apache) { throw 'Apache license missing' }
@("Frames $version and its Rust dependencies", 'Apache-2.0 applies where offered as an alternative.', '', $lines, '', $apache) | Set-Content -Encoding utf8 $notices
& target/wix/wix.exe build packaging/Frames.wxs -arch x64 -d "Version=$version" -d "Exe=$exe" -d "Notices=$notices" -intermediateFolder target/wix-obj -o $msi
if ($LASTEXITCODE) { throw 'WiX build failed' }
Get-FileHash -Algorithm SHA256 $exe,$msi,$notices | ForEach-Object {
    "$($_.Hash.ToLowerInvariant())  $(Split-Path $_.Path -Leaf)"
} | Set-Content -Encoding ascii "$out/SHA256SUMS.txt"
