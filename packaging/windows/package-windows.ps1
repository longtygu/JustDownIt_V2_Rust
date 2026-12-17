param(
    [string]$Version = "1.0.0",
    [switch]$SkipBuild,
    [switch]$SkipInstaller
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$DistDir = Join-Path $RepoRoot "dist"
$StageDir = Join-Path $DistDir "stage-win-x64"

if (-not $SkipBuild) {
    Write-Host "Building release binaries (jdi-desktop, jdi-native-host)..." -ForegroundColor Cyan
    Push-Location $RepoRoot
    try {
        cargo build --release -p jdi-desktop -p jdi-native-host -j 2
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

$DesktopExe = Join-Path $RepoRoot "target\release\jdi-desktop.exe"
$HostExe = Join-Path $RepoRoot "target\release\jdi-native-host.exe"
if (-not (Test-Path $DesktopExe)) { throw "Missing $DesktopExe" }
if (-not (Test-Path $HostExe)) { throw "Missing $HostExe" }

New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item $DesktopExe (Join-Path $StageDir "jdi-desktop.exe")
Copy-Item $HostExe (Join-Path $StageDir "jdi-native-host.exe")
Copy-Item (Join-Path $RepoRoot "LICENSE") (Join-Path $StageDir "LICENSE")
Copy-Item (Join-Path $RepoRoot "NOTICE") (Join-Path $StageDir "NOTICE")
Copy-Item (Join-Path $RepoRoot "DISCLAIMER.md") (Join-Path $StageDir "DISCLAIMER.md")
Copy-Item (Join-Path $RepoRoot "PRIVACY.md") (Join-Path $StageDir "PRIVACY.md")
Copy-Item (Join-Path $RepoRoot "THIRD_PARTY_NOTICES.md") (Join-Path $StageDir "THIRD_PARTY_NOTICES.md")
if (Test-Path (Join-Path $RepoRoot "README.md")) {
    Copy-Item (Join-Path $RepoRoot "README.md") (Join-Path $StageDir "README.md")
}
Copy-Item -Recurse (Join-Path $RepoRoot "extension") (Join-Path $StageDir "extension")
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "assets") | Out-Null
Copy-Item (Join-Path $RepoRoot "assets\AppIcon.ico") (Join-Path $StageDir "assets\AppIcon.ico")

$ZipName = "JustDownIt_v2_v${Version}_Win_x64-Portable.zip"
$ZipPath = Join-Path $DistDir $ZipName
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipPath -CompressionLevel Optimal
Write-Host "Created portable package: $ZipPath" -ForegroundColor Green

if (-not $SkipInstaller) {
    $Iscc = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if (-not $Iscc) {
        $Candidate = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
        if (Test-Path $Candidate) { $Iscc = $Candidate }
    }
    if ($Iscc) {
        $IsccPath = if ($Iscc -is [System.Management.Automation.CommandInfo]) { $Iscc.Source } else { $Iscc }
        & $IsccPath "/DMyAppVersion=$Version" (Join-Path $PSScriptRoot "JustDownIt.iss")
        if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
        Write-Host "Created Inno Setup installer in $DistDir" -ForegroundColor Green
    } else {
        throw "Inno Setup 6 (iscc.exe) not found. Install Inno Setup 6 or pass -SkipInstaller explicitly."
    }
}

Remove-Item -Recurse -Force $StageDir
