<#
.SYNOPSIS
    Packages Marantz M-CR510 Control as a Microsoft Store-ready MSIX installer (.msix).

.DESCRIPTION
    1. Locates the latest Windows 10/11 SDK makeappx.exe (and signtool.exe if -SignSelfSigned is used).
    2. Builds target\release\marantz-cr510.exe unless -SkipCargoBuild is specified.
    3. Ensures store\Assets\ PNGs exist (runs store\generate-assets.ps1 if missing).
    4. Renders AppxManifest.xml (UTF-8 without BOM) with the 4-part FileVersion (Major.Minor.Build.0).
    5. Stages files into target\msix-staging and runs makeappx.exe pack to emit dist\marantz-cr510-<ver>-x64.msix.

.PARAMETER PackageIdentityName
    Your reserved Microsoft Partner Center Package/Identity/Name (Product Identity page).

.PARAMETER Publisher
    Your Microsoft Partner Center Publisher DN (for example "CN=XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX").

.PARAMETER PublisherDisplayName
    Your Microsoft Partner Center PublisherDisplayName.

.PARAMETER SkipCargoBuild
    Reuse the existing target\release\marantz-cr510.exe without recompiling.

.PARAMETER SignSelfSigned
    Creates or reuses a local self-signed Code Signing certificate in Cert:\CurrentUser\My and signs
    the resulting .msix for local sideload testing (do NOT pass when uploading to Microsoft Partner Center;
    Microsoft Store applies its own signature during ingestion).
#>
[CmdletBinding()]
param(
    [string]$PackageIdentityName = 'guidooswald.marantzControl',
    [string]$DisplayName = 'marantzControl',
    [string]$Publisher = 'CN=4B938E11-DD71-4D17-BB73-B7B777963388',
    [string]$PublisherDisplayName = 'guidooswald',
    [switch]$SkipCargoBuild,
    [switch]$SignSelfSigned
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$StoreDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = Split-Path -Parent $StoreDir

function Find-WindowsKitTool {
    param([Parameter(Mandatory = $true)][string]$ToolName)
    $kitsRoot = 'C:\Program Files (x86)\Windows Kits\10\bin'
    if (-not (Test-Path $kitsRoot)) {
        throw "Windows SDK not found at '$kitsRoot'. Install Windows 10/11 SDK (App Certification Kit / MSIX tools)."
    }
    $found = Get-ChildItem -Path $kitsRoot -Recurse -Filter $ToolName -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } |
        Sort-Object { $_.FullName } -Descending |
        Select-Object -First 1
    if (-not $found) {
        throw "Could not find x64 '$ToolName' under '$kitsRoot'."
    }
    return $found.FullName
}

$MakeAppx = Find-WindowsKitTool -ToolName 'makeappx.exe'
$SignTool = if ($SignSelfSigned) { Find-WindowsKitTool -ToolName 'signtool.exe' } else { $null }

Push-Location $RepoRoot
try {
    if (-not $SkipCargoBuild) {
        Write-Host 'Stopping any running marantz-cr510.exe before release build...'
        Stop-Process -Name 'marantz-cr510' -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300

        Write-Host 'Building release executable (cargo build --release)...'
        cargo build --release
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE"
        }
    }

    $ExePath = Join-Path $RepoRoot 'target\release\marantz-cr510.exe'
    if (-not (Test-Path $ExePath)) {
        throw "Release binary not found at '$ExePath'. Re-run without -SkipCargoBuild."
    }

    # Microsoft Store requires a 4-part version with the 4th (Revision) component strictly 0.
    $RawFileVer = (Get-Item $ExePath).VersionInfo.FileVersion
    if (-not $RawFileVer) {
        throw "Failed to read PE FileVersion from '$ExePath'."
    }
    $Parts = ($RawFileVer.Trim() -split '\.')
    if ($Parts.Count -lt 3) {
        throw "Unexpected FileVersion format '$RawFileVer'; expected at least Major.Minor.Build."
    }
    $StoreVersion = "$($Parts[0]).$($Parts[1]).$($Parts[2]).0"

    $AssetsSrc = Join-Path $StoreDir 'Assets'
    if (-not (Test-Path (Join-Path $AssetsSrc 'Square150x150Logo.png'))) {
        Write-Host 'Store PNG assets missing; generating via store\generate-assets.ps1...'
        & (Join-Path $StoreDir 'generate-assets.ps1')
    }

    $StagingDir = Join-Path $RepoRoot 'target\msix-staging'
    if (Test-Path $StagingDir) {
        Remove-Item $StagingDir -Recurse -Force
    }
    New-Item -ItemType Directory -Force -Path $StagingDir | Out-Null
    $StagingAssets = Join-Path $StagingDir 'Assets'
    New-Item -ItemType Directory -Force -Path $StagingAssets | Out-Null

    Copy-Item -Path $ExePath -Destination (Join-Path $StagingDir 'marantz-cr510.exe') -Force
    Copy-Item -Path (Join-Path $AssetsSrc '*.png') -Destination $StagingAssets -Force

    $TemplatePath = Join-Path $StoreDir 'AppxManifest.template.xml'
    $ManifestXml = [System.IO.File]::ReadAllText($TemplatePath, [System.Text.Encoding]::UTF8)
    $ManifestXml = $ManifestXml.
        Replace('{{PACKAGE_IDENTITY_NAME}}', $PackageIdentityName).
        Replace('{{DISPLAY_NAME}}', $DisplayName).
        Replace('{{PUBLISHER}}', $Publisher).
        Replace('{{PUBLISHER_DISPLAY_NAME}}', $PublisherDisplayName).
        Replace('{{VERSION}}', $StoreVersion)

    # Write AppxManifest.xml as UTF-8 WITHOUT BOM to keep XML validators and Store ingestion happy.
    $Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText((Join-Path $StagingDir 'AppxManifest.xml'), $ManifestXml, $Utf8NoBom)

    $DistDir = Join-Path $RepoRoot 'dist'
    New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
    $MsixPath = Join-Path $DistDir "marantz-cr510-$StoreVersion-x64.msix"
    if (Test-Path $MsixPath) {
        Remove-Item $MsixPath -Force
    }

    Write-Host "Packing MSIX installer with $MakeAppx..."
    & $MakeAppx pack /o /d $StagingDir /p $MsixPath
    if ($LASTEXITCODE -ne 0) {
        throw "makeappx.exe failed with exit code $LASTEXITCODE"
    }

    if ($SignSelfSigned) {
        Write-Host "Signing MSIX locally with self-signed certificate ($Publisher)..."
        $Cert = Get-ChildItem -Path 'Cert:\CurrentUser\My' -CodeSigningCert |
            Where-Object { $_.Subject -eq $Publisher } |
            Sort-Object NotAfter -Descending |
            Select-Object -First 1
        if (-not $Cert) {
            $Cert = New-SelfSignedCertificate `
                -Type Custom `
                -Subject $Publisher `
                -KeyUsage DigitalSignature `
                -FriendlyName 'Marantz M-CR510 Local MSIX Test' `
                -CertStoreLocation 'Cert:\CurrentUser\My' `
                -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
        }
        & $SignTool sign /fd SHA256 /sha1 $Cert.Thumbprint $MsixPath
        if ($LASTEXITCODE -ne 0) {
            throw "signtool.exe failed with exit code $LASTEXITCODE"
        }
        Write-Host "Signed local sideload test package using thumbprint $($Cert.Thumbprint)."
        Write-Host "Note: Before double-clicking to sideload locally, trust the public key in Cert:\LocalMachine\Root (admin)."
    }

    Write-Host ''
    Write-Host "SUCCESS: Built Microsoft Store MSIX installer:"
    Write-Host "  Package : $MsixPath"
    Write-Host "  Version : $StoreVersion"
    Write-Host "  Identity: $PackageIdentityName | $Publisher"
    if (-not $SignSelfSigned) {
        Write-Host ''
        Write-Host 'Partner Center note:'
        Write-Host '  Before uploading to Microsoft Partner Center, pass your reserved Identity & Publisher ID:'
        Write-Host '  .\store\build-msix.ps1 -PackageIdentityName "<ReservedName>" -Publisher "CN=<PartnerCenterPublisherId>" -PublisherDisplayName "<YourPublisherName>"'
    }
} finally {
    Pop-Location
}
