[CmdletBinding()]
param(
    [string]$Tag,
    [string]$RepositoryUrl = 'https://github.com/Rajsitaula/glassdrift-oss',
    [string]$InnoCompiler,
    [switch]$IncludeSource
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Join-Path $PSScriptRoot '..')
$root = (Get-Location).Path
$target = 'x86_64-pc-windows-msvc'
$metadata = cargo metadata --locked --format-version 1 --filter-platform $target | ConvertFrom-Json
$project = $metadata.packages | Where-Object id -EQ $metadata.resolve.root
$version = $project.version
if ($Tag -and $Tag -cne "v$version") { throw "Tag $Tag must match Cargo version v$version" }
$stem = "GlassDrift-$version-Windows-x64"
$dist = Join-Path $root 'dist'

if (!$InnoCompiler) {
    $machinePrograms = [Environment]::GetEnvironmentVariable('ProgramFiles(x86)')
    $InnoCompiler = @(
        "$env:LOCALAPPDATA/Programs/Inno Setup 6/ISCC.exe"
        "$machinePrograms/Inno Setup 6/ISCC.exe"
        (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
    ) | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
}
if (!$InnoCompiler) { throw 'Install Inno Setup 6.7.3 or pass -InnoCompiler.' }

$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "--remap-path-prefix=$root=/glassdrift"
    "--remap-path-prefix=$cargoHome=/cargo"
    '-C', 'link-arg=/Brepro'
) -join [char]0x1f
cargo build --locked --release --target $target

function Write-Zip([string]$Directory, [string]$Archive) {
    $base = [IO.Path]::GetFullPath($Directory)
    $zip = [IO.Compression.ZipFile]::Open($Archive, [IO.Compression.ZipArchiveMode]::Create)
    try {
        $epoch = [DateTimeOffset]::Parse('2000-01-01T00:00:00Z')
        $files = [string[]]@(Get-ChildItem -LiteralPath $base -Recurse -Force -File | ForEach-Object FullName)
        [Array]::Sort($files, [StringComparer]::Ordinal)
        foreach ($file in $files) {
            $entry = $zip.CreateEntry([IO.Path]::GetRelativePath($base, $file).Replace('\','/'), [IO.Compression.CompressionLevel]::Optimal)
            $entry.LastWriteTime = $epoch
            $inputStream = [IO.File]::OpenRead($file)
            try {
                $outputStream = $entry.Open()
                try { $inputStream.CopyTo($outputStream) }
                finally { $outputStream.Dispose() }
            }
            finally { $inputStream.Dispose() }
        }
    }
    finally { $zip.Dispose() }
}

$work = Join-Path $dist ([guid]::NewGuid().ToString())
$stage = Join-Path $work 'portable'
New-Item -ItemType Directory -Path "$stage/licenses", "$stage/scripts" -Force | Out-Null
try {
    Copy-Item -LiteralPath "target/$target/release/glassdrift.exe", 'LICENSE', 'THIRD_PARTY_NOTICES.md' -Destination $stage
    Copy-Item -LiteralPath 'scripts/claude-usage.ps1' -Destination "$stage/scripts"
    Copy-Item -LiteralPath 'assets/fonts/poppins/OFL.txt' -Destination "$stage/licenses/Poppins-OFL.txt"
    $iconNotices = @('NOTICE.md', 'lucide/LICENSE', 'lobe/LICENSE', 'simple-icons/LICENSE.md', 'simple-icons/DISCLAIMER.md')
    foreach ($notice in $iconNotices) {
        $destination = Join-Path "$stage/licenses/widget-icons" $notice
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
        Copy-Item -LiteralPath "assets/widget-icons/$notice" -Destination $destination
    }

    foreach ($package in $metadata.packages | Where-Object source) {
        $packageDir = Split-Path -Parent $package.manifest_path
        $pattern = '^(licen[cs]e|copying|copyright|notice|unlicense)([-_.].*)?$'
        $notices = @(Get-ChildItem -LiteralPath $packageDir -File | Where-Object Name -Match $pattern)
        if (!$notices.Count -and $package.license_file) {
            $notices = @(Get-Item -LiteralPath (Join-Path $packageDir $package.license_file))
        }
        if (!$notices.Count) {
            $notices = @(Get-ChildItem -LiteralPath $packageDir -Recurse -File | Where-Object Name -Match $pattern)
        }
        if (!$notices.Count) { $notices = @(Get-ChildItem -LiteralPath $packageDir -File -Filter README*) }
        if (!$notices.Count) { throw "No license or README found for $($package.name)" }
        $licenseDir = Join-Path "$stage/licenses" "$($package.name)-$($package.version)"
        New-Item -ItemType Directory -Path $licenseDir | Out-Null
        foreach ($notice in $notices) {
            $destination = Join-Path $licenseDir ([IO.Path]::GetRelativePath($packageDir, $notice.FullName))
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
            Copy-Item -LiteralPath $notice.FullName -Destination $destination
        }
        "$($package.name) $($package.version) — $($package.license)" | Set-Content -Encoding utf8 "$licenseDir/SPDX.txt"
    }
    Copy-Item -LiteralPath (Join-Path (Split-Path -Parent $InnoCompiler) 'license.txt') -Destination "$stage/licenses/Inno-Setup.txt"

    Get-ChildItem -LiteralPath $stage -Recurse -File | ForEach-Object {
        $_.CreationTimeUtc = [DateTime]'2000-01-01T00:00:00Z'
        $_.LastWriteTimeUtc = [DateTime]'2000-01-01T00:00:00Z'
    }
    Write-Zip $stage "$work/$stem.zip"
    & $InnoCompiler "/DVersion=$version" "/DPublishUrl=$RepositoryUrl" "/DStageDir=$stage" "/O$work" '/Qp' 'installer/glassdrift.iss'

    if ($IncludeSource) {
        $source = Join-Path $work 'source'
        New-Item -ItemType Directory -Path $source, "$source/.cargo" | Out-Null
        git archive --format=zip "--output=$work/tracked.zip" HEAD
        [IO.Compression.ZipFile]::ExtractToDirectory("$work/tracked.zip", $source)
        Push-Location $source
        try {
            cargo vendor --locked --versioned-dirs vendor | Set-Content -Encoding utf8 '.cargo/config.toml'
            cargo metadata --locked --offline --format-version 1 --filter-platform $target | Out-Null
        }
        finally { Pop-Location }
        Write-Zip $source "$work/GlassDrift-$version-source.zip"
    }

    $names = @("$stem.zip", "$stem-Setup.exe")
    if ($IncludeSource) { $names += "GlassDrift-$version-source.zip" }
    $names | ForEach-Object {
        $hash = (Get-FileHash -LiteralPath "$work/$_" -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $_"
    } | Set-Content -Encoding ascii "$work/SHA256SUMS.txt"
    foreach ($name in $names + 'SHA256SUMS.txt') {
        Move-Item -LiteralPath "$work/$name" -Destination "$dist/$name" -Force
    }
}
finally {
    if ([IO.Path]::GetDirectoryName($work) -ne $dist) { throw "Unexpected staging path: $work" }
    Remove-Item -LiteralPath $work -Recurse -Force
}
