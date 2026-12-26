# Per-user registration. Leave extension defaults and UserChoice untouched.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot 'target\release\frames.exe'
$directory = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\Frames'
$exe = Join-Path $directory 'frames.exe'
$types = '.jpg','.jpeg','.jfif','.png','.bmp','.tif','.tiff','.gif','.webp','.heic','.heif','.avif','.dng','.ico'
$classes = 'Software\Classes'
$app = "$classes\Applications\frames.exe"
$cap = 'Software\Frames\Capabilities'
$command = '"' + $exe + '" "%1"'
$icon = '"' + $exe + '",0'

function Set-FramesRegistrationValue([string]$Key, [string]$Name, [string]$Value) {
    $item = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($Key)
    try { $item.SetValue($Name, $Value, [Microsoft.Win32.RegistryValueKind]::String) }
    finally { $item.Dispose() }
}

if (!(Test-Path -LiteralPath $source -PathType Leaf)) { throw 'Build the release executable first.' }
[void][IO.Directory]::CreateDirectory($directory)
if ((Test-Path -LiteralPath $exe) -and (Get-Item -LiteralPath $exe).VersionInfo.ProductName -ne 'Frames') {
    throw "An unrelated executable exists at $exe."
}
if (!(Test-Path -LiteralPath $exe) -or (Get-FileHash -LiteralPath $source).Hash -ne (Get-FileHash -LiteralPath $exe).Hash) {
    Copy-Item -LiteralPath $source -Destination $exe -Force
}
Set-FramesRegistrationValue "$classes\Frames.Photo" '' 'Frames photo'
Set-FramesRegistrationValue $app 'FriendlyAppName' 'Frames'
foreach ($handler in @("$classes\Frames.Photo",$app)) {
    Set-FramesRegistrationValue "$handler\DefaultIcon" '' $icon
    Set-FramesRegistrationValue "$handler\shell\open\command" '' $command
}
Set-FramesRegistrationValue $cap 'ApplicationName' 'Frames'
Set-FramesRegistrationValue $cap 'ApplicationDescription' 'Browse and view photos in local and synced folders.'
Set-FramesRegistrationValue $cap 'ApplicationIcon' $icon
foreach ($type in $types) {
    Set-FramesRegistrationValue "$app\SupportedTypes" $type ''
    Set-FramesRegistrationValue "$classes\$type\OpenWithProgids" 'Frames.Photo' ''
    Set-FramesRegistrationValue "$cap\FileAssociations" $type 'Frames.Photo'
}
Set-FramesRegistrationValue 'Software\RegisteredApplications' 'Frames' $cap
Set-FramesRegistrationValue 'Software\Microsoft\Windows\CurrentVersion\App Paths\frames.exe' '' $exe
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Frames.lnk'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
$link.TargetPath = $exe
$link.WorkingDirectory = $directory
$link.IconLocation = "$exe,0"
$link.Description = 'Frames photo and video gallery'
$link.Save()
if (!('Frames.ShellNotify' -as [type])) {
    Add-Type -Name ShellNotify -Namespace Frames -MemberDefinition '[System.Runtime.InteropServices.DllImport("shell32.dll")] public static extern void SHChangeNotify(int eventId, uint flags, System.IntPtr item1, System.IntPtr item2);'
}
[Frames.ShellNotify]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)
Write-Output "Registered $exe for $($types.Count) photo extensions."
