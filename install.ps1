# Install the Check CLI and its agent skill on Windows.
#
#   irm https://raw.githubusercontent.com/codesoda/check-cli/main/install.ps1 | iex
#
# Optional environment variables:
#   CHECK_VERSION      release tag, for example v0.1.0 (default: latest)
#   CHECK_INSTALL_DIR  where to put check.exe (default: %LOCALAPPDATA%\Programs\check\bin)
#   CHECK_AGENT_NOTE   yes or no, to skip the question about agent instructions
#   CHECK_NO_PATH      set to 1 to leave your PATH unchanged

# A script block keeps variables out of your session. Errors use `throw`,
# because `exit` would close the shell that ran `iex`.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = 'codesoda/check-cli'
    $marker = '<!-- check-cli -->'
    $userHome = $env:USERPROFILE

    $version = $env:CHECK_VERSION
    if (-not $version) {
        # Follow the redirect to the tag. The GitHub API has a low anonymous rate limit.
        $response = (Invoke-WebRequest -UseBasicParsing -Method Head "https://github.com/$repo/releases/latest").BaseResponse
        $final = if ($response.ResponseUri) { $response.ResponseUri } else { $response.RequestMessage.RequestUri }
        if ("$final" -notmatch '/tag/([^/]+)$') { throw 'Cannot find the latest release.' }
        $version = $Matches[1]
    }
    if ($version -eq $env:CHECK_CURRENT_VERSION) {
        Write-Host "Check $version is already the latest release. Use --force to reinstall."
        return
    }
    # ARM64 Windows runs the x86_64 binary under emulation.
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'Check needs 64-bit Windows.' }
    $name = "check-$version-x86_64-pc-windows-msvc"

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        Write-Host "Downloading Check $version"
        foreach ($file in "$name.zip", "$name.zip.sha256") {
            Invoke-WebRequest -UseBasicParsing "https://github.com/$repo/releases/download/$version/$file" -OutFile (Join-Path $tmp $file)
        }
        $expected = (-split (Get-Content -Raw (Join-Path $tmp "$name.zip.sha256")))[0]
        $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $tmp "$name.zip")).Hash
        if ($actual -ne $expected) { throw 'Checksum mismatch.' }
        Expand-Archive -Path (Join-Path $tmp "$name.zip") -DestinationPath $tmp
        $source = Join-Path $tmp $name

        $bin = $env:CHECK_INSTALL_DIR
        if (-not $bin) { $bin = Join-Path $env:LOCALAPPDATA 'Programs\check\bin' }
        New-Item -ItemType Directory -Force -Path $bin | Out-Null
        # Windows cannot overwrite a running program, but it can rename one.
        $exe = Join-Path $bin 'check.exe'
        Get-ChildItem -Path $bin -Filter 'check.exe.*.old' -ErrorAction SilentlyContinue |
            Remove-Item -Force -ErrorAction SilentlyContinue
        $old = $null
        if (Test-Path $exe) {
            $old = "$exe.$([IO.Path]::GetRandomFileName()).old"
            Move-Item -Force $exe $old
        }
        try {
            Copy-Item -Force (Join-Path $source 'check.exe') $exe
        } catch {
            if ($old) { Move-Item -Force $old $exe }
            throw
        }
        # This fails while the old program still runs; the next install removes it.
        if ($old) { Remove-Item -Force $old -ErrorAction SilentlyContinue }
        Write-Host "Installed $bin\check.exe"

        $skills = @(Join-Path $userHome '.agents')
        foreach ($agent in '.claude', '.codex') {
            $path = Join-Path $userHome $agent
            if (Test-Path -PathType Container $path) { $skills += $path }
        }
        foreach ($root in $skills) {
            $dir = Join-Path $root 'skills\check'
            New-Item -ItemType Directory -Force -Path $dir | Out-Null
            Copy-Item -Force (Join-Path $source 'SKILL.md') (Join-Path $dir 'SKILL.md')
            Write-Host "Installed the skill to $dir"
        }
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }

    $note = @(
        ''
        $marker
        '## Check'
        ''
        'Use the `check` CLI for questions, approvals, decisions and follow-ups that must outlive the conversation. Follow the `check` skill. Run `check` from the workspace root.'
        ''
    ) -join "`n"
    $found = $false
    foreach ($relative in 'AGENTS.md', 'CLAUDE.md', '.claude\CLAUDE.md', '.codex\AGENTS.md') {
        $file = Join-Path $userHome $relative
        if (-not (Test-Path -PathType Leaf $file)) { continue }
        $found = $true
        if (Select-String -Quiet -SimpleMatch -Pattern $marker -Path $file) {
            Write-Host "$file already has the Check note"
            continue
        }
        $yes = $env:CHECK_AGENT_NOTE -eq 'yes'
        if (-not $env:CHECK_AGENT_NOTE -and [Environment]::UserInteractive -and -not [Console]::IsInputRedirected) {
            # `powershell -NonInteractive` cannot ask. Treat that as no.
            try { $yes = (Read-Host "Add a short note about Check to $file? [y/N]") -match '^(y|yes)$' } catch { $yes = $false }
        }
        if ($yes) {
            # Keep the file's encoding: Windows PowerShell often writes UTF-16.
            $reader = New-Object IO.StreamReader($file, (New-Object Text.UTF8Encoding($false)), $true)
            try { $null = $reader.Peek(); $encoding = $reader.CurrentEncoding } finally { $reader.Dispose() }
            [IO.File]::AppendAllText($file, $note, $encoding)
            Write-Host "Added the note to $file"
        }
    }
    if (-not $found) { Write-Host 'No AGENTS.md or CLAUDE.md found, so no note was added' }

    if ($env:CHECK_NO_PATH -ne '1') {
        # Edit the registry value directly so that entries like %USERPROFILE% stay unexpanded.
        $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        $current = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        if (($current -split ';') -notcontains $bin) {
            $updated = (@($current.TrimEnd(';'), $bin) | Where-Object { $_ }) -join ';'
            $key.SetValue('Path', $updated, 'ExpandString')
            # Setting any variable this way tells Windows that the environment changed.
            [Environment]::SetEnvironmentVariable('CHECK_PATH_REFRESH', '1', 'User')
            [Environment]::SetEnvironmentVariable('CHECK_PATH_REFRESH', $null, 'User')
            Write-Host "Added $bin to your user PATH. Open a new terminal to use 'check'."
        }
        $key.Close()
        if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$env:Path;$bin" }
    }
}
