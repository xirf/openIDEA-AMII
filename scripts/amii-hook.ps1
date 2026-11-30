# Zero-dependency Windows PowerShell / pwsh hook forwarder for OpenIDEA AMII.
# Forwards raw AI tool payloads (agy, claude, codex) or CLI flags into JSONL lines
# inside `hook_event.json` for Rust-side normalization in OpenIDEA AMII.

$ErrorActionPreference = 'SilentlyContinue'

function Escape-JsonString {
    param([string]$Value)
    if ($null -eq $Value) { return '""' }
    return [string]($Value | ConvertTo-Json -Compress)
}

try {
    $rawPayload = ""
    $argSource = ""
    $argEvent = ""
    $argCmd = ""
    $argExit = $null
    $argOutcome = ""
    $argCategory = ""
    $argTitle = ""
    $argCwd = ""
    $argOut = ""
    $jsonStdout = $false

    for ($i = 0; $i -lt $args.Length; $i++) {
        $flag = [string]$args[$i]
        switch ($flag) {
            { $_ -in @('--source', '-source') } {
                if ($i + 1 -lt $args.Length) { $argSource = [string]$args[++$i] }
            }
            { $_ -in @('--event', '-event') } {
                if ($i + 1 -lt $args.Length) { $argEvent = [string]$args[++$i] }
            }
            { $_ -in @('--cmd', '-cmd') } {
                if ($i + 1 -lt $args.Length) { $argCmd = [string]$args[++$i] }
            }
            { $_ -in @('--exit', '-exit') } {
                if ($i + 1 -lt $args.Length) {
                    $parsed = 0
                    if ([int]::TryParse([string]$args[++$i], [ref]$parsed)) {
                        $argExit = $parsed
                    }
                }
            }
            { $_ -in @('--outcome', '-outcome') } {
                if ($i + 1 -lt $args.Length) { $argOutcome = [string]$args[++$i] }
            }
            { $_ -in @('--category', '-category') } {
                if ($i + 1 -lt $args.Length) { $argCategory = [string]$args[++$i] }
            }
            { $_ -in @('--title', '-title') } {
                if ($i + 1 -lt $args.Length) { $argTitle = [string]$args[++$i] }
            }
            { $_ -in @('--cwd', '-cwd') } {
                if ($i + 1 -lt $args.Length) { $argCwd = [string]$args[++$i] }
            }
            { $_ -in @('--out', '-out') } {
                if ($i + 1 -lt $args.Length) { $argOut = [string]$args[++$i] }
            }
            { $_ -in @('--json-stdout', '-json-stdout') } {
                $jsonStdout = $true
            }
            default {
                if (-not $flag.StartsWith('-') -and [string]::IsNullOrEmpty($rawPayload) -and $flag.TrimStart().StartsWith('{')) {
                    $rawPayload = $flag
                }
            }
        }
    }

    if ([string]::IsNullOrEmpty($rawPayload) -and [Console]::IsInputRedirected) {
        $rawPayload = [Console]::In.ReadToEnd()
    }

    if (-not [string]::IsNullOrEmpty($argOut)) {
        if ($argOut -eq '~' -or $argOut.StartsWith('~/') -or $argOut.StartsWith('~\')) {
            $homeDir = [Environment]::GetFolderPath('UserProfile')
            $outPath = Join-Path $homeDir ($argOut.Substring(1).TrimStart('/', '\'))
        } else {
            $outPath = $argOut
        }
    } else {
        $scriptDir = $PSScriptRoot
        if ([string]::IsNullOrEmpty($scriptDir) -and $MyInvocation.MyCommand.Path) {
            $scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
        }
        $outPath = if ($scriptDir) { Join-Path $scriptDir 'hook_event.json' } else { 'hook_event.json' }
    }

    $rawFlat = ($rawPayload -replace '[\r\n]+', ' ').Trim()
    $printJson = $jsonStdout -or ($rawFlat -match '"(hookEventName|toolCall|terminationReason)"')
    $eventId = "$([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds())-$PID"

    $parts = New-Object System.Collections.Generic.List[string]
    $parts.Add("`"_amiiId`":$(Escape-JsonString $eventId)")
    if (-not [string]::IsNullOrEmpty($argSource))   { $parts.Add("`"_amiiSource`":$(Escape-JsonString $argSource)") }
    if (-not [string]::IsNullOrEmpty($argEvent))    { $parts.Add("`"_amiiEvent`":$(Escape-JsonString $argEvent)") }
    if (-not [string]::IsNullOrEmpty($argCmd))      { $parts.Add("`"_amiiCommand`":$(Escape-JsonString $argCmd)") }
    if ($null -ne $argExit)                         { $parts.Add("`"_amiiExitCode`":$argExit") }
    if (-not [string]::IsNullOrEmpty($argOutcome))  { $parts.Add("`"_amiiOutcome`":$(Escape-JsonString $argOutcome)") }
    if (-not [string]::IsNullOrEmpty($argCategory)) { $parts.Add("`"_amiiCategory`":$(Escape-JsonString $argCategory)") }
    if (-not [string]::IsNullOrEmpty($argTitle))    { $parts.Add("`"_amiiTitle`":$(Escape-JsonString $argTitle)") }
    if (-not [string]::IsNullOrEmpty($argCwd))      { $parts.Add("`"_amiiCwd`":$(Escape-JsonString $argCwd)") }
    if ($rawFlat.StartsWith('{') -and $rawFlat.EndsWith('}')) {
        $parts.Add("`"_amiiRaw`":$rawFlat")
    }

    $line = '{' + ($parts -join ',') + '}'

    $parentDir = Split-Path -Parent $outPath
    if (-not [string]::IsNullOrEmpty($parentDir) -and -not (Test-Path -LiteralPath $parentDir)) {
        New-Item -ItemType Directory -Path $parentDir -Force | Out-Null
    }

    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    $mutex = $null
    $acquired = $false
    try {
        $mutex = New-Object System.Threading.Mutex($false, 'Local\OpenIdeaAmiiHookLock')
        $acquired = $mutex.WaitOne(500)
    } catch {
        $acquired = $false
    }

    try {
        [System.IO.File]::AppendAllText($outPath, $line + "`n", $utf8NoBom)
        $existingLines = [System.IO.File]::ReadAllLines($outPath, $utf8NoBom)
        if ($existingLines.Length -gt 32) {
            $startIdx = $existingLines.Length - 16
            $tail = $existingLines[$startIdx..($existingLines.Length - 1)]
            [System.IO.File]::WriteAllText($outPath, (($tail -join "`n") + "`n"), $utf8NoBom)
        }
    } finally {
        if ($acquired -and $null -ne $mutex) {
            try { $mutex.ReleaseMutex() } catch {}
        }
        if ($null -ne $mutex) {
            try { $mutex.Dispose() } catch {}
        }
    }

    if ($printJson) {
        [Console]::Out.WriteLine('{}')
    }
} catch {}

exit 0
