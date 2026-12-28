# Claude Code statusLine command. Persist only rate-limit data from stdin.
$ErrorActionPreference = 'Stop'
$payload = [Console]::In.ReadToEnd() | ConvertFrom-Json
$limits = $payload.rate_limits
if ($null -eq $limits) { return }
if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) { return }
$dir = Join-Path $env:LOCALAPPDATA 'GlassDrift OSS'
[void][IO.Directory]::CreateDirectory($dir)
$target = Join-Path $dir 'claude-usage.json'
$temp = Join-Path $dir ("claude-usage-{0}.tmp" -f [guid]::NewGuid())
try {
    $json = @{ rate_limits = $limits } | ConvertTo-Json -Depth 8 -Compress
    [IO.File]::WriteAllText($temp, $json, [Text.UTF8Encoding]::new($false))
    try {
        [IO.File]::Move($temp, $target)
    } catch [IO.IOException] {
        [IO.File]::Replace($temp, $target, "$temp.bak")
    }
} finally {
    [IO.File]::Delete($temp)
    [IO.File]::Delete("$temp.bak")
}
