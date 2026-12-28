[CmdletBinding()]
param([Parameter(Mandatory)][string]$Installer)

$ErrorActionPreference = 'Stop'
$Installer = (Resolve-Path -LiteralPath $Installer).Path
$installKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{2369A42D-4B81-4C56-8DAE-CA36310D424D}_is1'
$startLink = Join-Path ([Environment]::GetFolderPath('Programs')) 'GlassDrift.lnk'
$startupLink = Join-Path ([Environment]::GetFolderPath('Startup')) 'GlassDrift OSS.lnk'
foreach ($item in @($installKey, $startLink, $startupLink)) {
    if (Test-Path -LiteralPath $item) { throw 'Use a test account with no existing GlassDrift install or shortcuts.' }
}
$installDir = Join-Path $env:TEMP "GlassDrift-Installer-QA-$([guid]::NewGuid())"
$installed = Join-Path $installDir 'glassdrift.exe'
$uninstaller = Join-Path $installDir 'unins000.exe'
$argsCommon = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')

function Invoke-Setup([string]$Tasks) {
    $process = Start-Process -FilePath $Installer -ArgumentList ($argsCommon + @("/DIR=""$installDir""", "/TASKS=$Tasks")) -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "Installer exited with $($process.ExitCode)" }
}

try {
    Invoke-Setup 'startup'
    foreach ($item in @($installed, $startupLink, $startLink, $installKey)) {
        if (!(Test-Path -LiteralPath $item)) { throw "Fresh install did not create $item" }
    }
    $hash = (Get-FileHash -LiteralPath $installed).Hash
    Invoke-Setup ''
    if ((Get-FileHash -LiteralPath $installed).Hash -ne $hash -or (Test-Path -LiteralPath $startupLink)) {
        throw 'Reinstall did not preserve the executable or update the startup task.'
    }
}
finally {
    if (Test-Path -LiteralPath $uninstaller) {
        $process = Start-Process -FilePath $uninstaller -ArgumentList $argsCommon -WindowStyle Hidden -Wait -PassThru
        if ($process.ExitCode -ne 0) { throw "Uninstaller exited with $($process.ExitCode)" }
    }
}
foreach ($item in @($installed, $startupLink, $startLink, $installKey)) {
    if (Test-Path -LiteralPath $item) { throw "Uninstall left behind $item" }
}
'Install, reinstall and uninstall passed.'
