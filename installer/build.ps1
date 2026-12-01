# Builds UnknownMenuSetup.exe with the .NET Framework 4 compiler that comes with Windows.
#   .\installer\build.ps1 -Dll dll\target\release\xinput1_4.dll              embeds it and mod-menu-data\make_pictures.py
#   .\installer\build.ps1 -Dll <dll> -Shots docs\setup                       also saves a picture of each page there
# The DLL: dll\ (cargo build --release there; see dll\Cargo.toml).
param(
    [Parameter(Mandatory = $true)][string]$Dll,
    [string]$Out,
    [string]$Shots
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$repo = Split-Path -Parent $here
if (-not $Out) { $Out = Join-Path $here 'UnknownMenuSetup.exe' }
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path $csc)) { throw "No $csc (the .NET Framework 4 compiler)." }
$pictures = Join-Path $repo 'mod-menu-data\make_pictures.py'
& $csc -nologo -target:winexe -platform:x64 -optimize+ "-out:$Out" `
    -r:System.dll -r:System.Core.dll -r:System.Drawing.dll -r:System.Windows.Forms.dll `
    "-resource:$((Resolve-Path $Dll).Path),xinput1_4.dll" "-resource:$pictures,make_pictures.py" `
    (Join-Path $here 'UnknownMenuSetup.cs') (Join-Path $here 'VehicleList.cs')
if ($LASTEXITCODE -ne 0) { throw "csc failed ($LASTEXITCODE)" }
$item = Get-Item $Out
"{0}  {1:N0} bytes  SHA-256 {2}" -f $item.FullName, $item.Length, (Get-FileHash $Out -Algorithm SHA256).Hash.ToLowerInvariant()
if ($Shots) {
    $p = Start-Process -FilePath $Out -ArgumentList @('--shots', (New-Item -ItemType Directory -Force $Shots).FullName) -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "shots failed ($($p.ExitCode))" }
    Get-ChildItem $Shots -Filter *.png | ForEach-Object { $_.Name }
}
