# Run install.ps1 against the latest release in a throwaway profile.
# Needs network access. It changes the user PATH, so run it only on a
# disposable machine such as a CI runner.
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'This test changes your user PATH. It runs only in CI.' }

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$shell = (Get-Process -Id $PID).Path
$tmp = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
$marker = '<!-- check-cli -->'

function Assert($condition, $message) { if (-not $condition) { throw "FAIL: $message" } }
function Count-Notes($file) { @(Select-String -SimpleMatch -Pattern $marker -Path $file).Count }

# A child shell runs the script the way `irm | iex` does.
function Install($profileDir, $settings) {
    $env:USERPROFILE = $profileDir
    $env:LOCALAPPDATA = Join-Path $profileDir 'local'
    foreach ($name in 'CHECK_VERSION', 'CHECK_INSTALL_DIR', 'CHECK_AGENT_NOTE', 'CHECK_NO_PATH') {
        [Environment]::SetEnvironmentVariable($name, $settings[$name], 'Process')
    }
    $command = "Get-Content -Raw '$repo\install.ps1' | Invoke-Expression"
    & $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command $command | Out-Host
    return $LASTEXITCODE
}

$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
$originalPath = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
try {
    # Without agent folders, and unable to ask: binary and shared skill only.
    $plain = Join-Path $tmp 'plain'
    New-Item -ItemType Directory -Force $plain | Out-Null
    Set-Content (Join-Path $plain 'AGENTS.md') 'mine'
    $key.SetValue('Path', '%USERPROFILE%\seed', 'ExpandString')
    Assert ((Install $plain @{}) -eq 0) 'install failed'
    $bin = Join-Path $plain 'local\Programs\check\bin'
    & (Join-Path $bin 'check.exe') --version
    Assert ($LASTEXITCODE -eq 0) 'check.exe does not run'
    Assert (Test-Path (Join-Path $plain '.agents\skills\check\SKILL.md')) 'no shared skill'
    Assert (-not (Test-Path (Join-Path $plain '.claude'))) 'created .claude'
    Assert (-not (Test-Path (Join-Path $plain '.codex'))) 'created .codex'
    Assert ((Count-Notes (Join-Path $plain 'AGENTS.md')) -eq 0) 'edited AGENTS.md without consent'

    # PATH gains the folder once, and existing entries stay unexpanded.
    Assert ((Install $plain @{ CHECK_AGENT_NOTE = 'no' }) -eq 0) 'reinstall failed'
    $path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    Assert ($path -eq "%USERPROFILE%\seed;$bin") "unexpected PATH: $path"

    # With agent folders: skill in each, one note per file, encodings kept.
    $agents = Join-Path $tmp 'agents'
    New-Item -ItemType Directory -Force (Join-Path $agents '.claude'), (Join-Path $agents '.codex') | Out-Null
    $utf16 = Join-Path $agents 'AGENTS.md'
    $utf8 = Join-Path $agents '.claude\CLAUDE.md'
    'mine' | Out-File -Encoding unicode $utf16
    [IO.File]::WriteAllText($utf8, "mine`n")
    $settings = @{ CHECK_AGENT_NOTE = 'yes'; CHECK_NO_PATH = '1'; CHECK_INSTALL_DIR = (Join-Path $agents 'bin') }
    foreach ($run in 1, 2) { Assert ((Install $agents $settings) -eq 0) 'install with notes failed' }
    foreach ($root in '.agents', '.claude', '.codex') {
        Assert (Test-Path (Join-Path $agents "$root\skills\check\SKILL.md")) "no skill in $root"
    }
    foreach ($file in $utf16, $utf8) {
        Assert ((Count-Notes $file) -eq 1) "$file has $(Count-Notes $file) notes"
        Assert ((Get-Content $file)[0] -eq 'mine') "$file lost its content"
    }
    $bytes = [IO.File]::ReadAllBytes($utf16)
    Assert ($bytes[0] -eq 0xFF -and $bytes[1] -eq 0xFE -and $bytes[-1] -eq 0) 'UTF-16 was not kept'
    Assert (-not ([IO.File]::ReadAllBytes($utf8) -contains 0)) 'UTF-8 was not kept'

    # `check update` replaces the binary that is running it.
    if ($env:CHECK_BUILD) {
        $update = Join-Path $tmp 'update'
        $updateBin = Join-Path $update 'bin'
        New-Item -ItemType Directory -Force $updateBin | Out-Null
        $copy = Join-Path $updateBin 'check.exe'
        Copy-Item (Join-Path $repo $env:CHECK_BUILD) $copy
        $before = (Get-FileHash $copy).Hash
        $env:USERPROFILE = $update
        & $copy update --force
        Assert ($LASTEXITCODE -eq 0) 'update failed'
        Assert ((Get-FileHash $copy).Hash -ne $before) 'update did not replace the binary'
        Assert (Test-Path (Join-Path $update '.agents\skills\check\SKILL.md')) 'update installed no skill'
    }

    # A missing release fails and installs nothing.
    $missing = Join-Path $tmp 'missing'
    New-Item -ItemType Directory -Force $missing | Out-Null
    Assert ((Install $missing @{ CHECK_VERSION = 'v0.0.0' }) -ne 0) 'a missing release succeeded'
    # PowerShell writes its own caches here, so look only for what we install.
    foreach ($made in '.agents', 'local\Programs\check') {
        Assert (-not (Test-Path (Join-Path $missing $made))) "a failed install created $made"
    }
} finally {
    $key.SetValue('Path', $originalPath, 'ExpandString')
    $key.Close()
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
Write-Host 'install.ps1: all checks passed'
exit 0
