# Install the latest prebuilt compote release on Windows, for the current user.
#
#   irm https://raw.githubusercontent.com/haksolot/compote/main/scripts/get.ps1 | iex
#
# Downloads the archive from the GitHub release, checks it against the release's SHA256SUMS,
# refuses it on any mismatch, installs it to %LOCALAPPDATA%\Programs\compote, and adds that folder
# to your PATH. No administrator rights. An upgrade replaces the folder whole. Nothing else on
# the system changes, and your login, SDK and paired devices (%APPDATA%\compote) stay as they are.
#
#   $env:COMPOTE_VERSION = '0.2.0'      install this version instead of the latest
#   $env:COMPOTE_INSTALL_DIR = 'D:\compote'   install in this folder instead
#   $env:COMPOTE_NO_PATH = '1'          leave PATH alone
#   $env:COMPOTE_UNINSTALL = '1'        remove compote instead
#   $env:COMPOTE_FROM = '<folder>'      install the programs of this folder, downloading nothing
#                                       (install.ps1)
#
# Works in Windows PowerShell 5.1 and PowerShell 7. Everything runs inside a function called on
# the last line, so a download cut short runs nothing. ASCII only: 5.1 misreads anything else.

function Install-Compote {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'  # 5.1 downloads many times slower with its bar
    $releases = if ($env:COMPOTE_RELEASES_URL) { $env:COMPOTE_RELEASES_URL } else { 'https://github.com/haksolot/compote/releases' }
    $folder = if ($env:COMPOTE_INSTALL_DIR) { $env:COMPOTE_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\compote' }
    $folder = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($folder).TrimEnd('\')

    # Whether a folder is an installed compote, and not something of the user's.
    function Test-Compote($path) {
        (Test-Path -LiteralPath (Join-Path $path 'compote.exe') -PathType Leaf) -and
        (Test-Path -LiteralPath (Join-Path $path 'compote-device.exe') -PathType Leaf)
    }

    # Adds the folder to the user's PATH, or takes it away. Read and written in the registry, since
    # .NET would expand the %VARIABLES% that other entries hold.
    function Set-UserPath([bool] $present) {
        if ($env:COMPOTE_NO_PATH) { return }
        $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        try {
            $old = [string] $key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
            $entries = @($old -split ';' | Where-Object { $_ -and $_.TrimEnd('\') -ne $folder })
            if ($present) { $entries += $folder }
            $new = $entries -join ';'
            $listed = @($old -split ';' | Where-Object { $_.TrimEnd('\') -eq $folder }).Count
            if ($listed -eq [int] $present) { return }
            $key.SetValue('Path', $new, 'ExpandString')
        } finally { $key.Close() }
        # Tells the programs that are running, such as Explorer: .NET does it for its own changes.
        [Environment]::SetEnvironmentVariable('COMPOTE_PATH_CHANGED', '1', 'User')
        [Environment]::SetEnvironmentVariable('COMPOTE_PATH_CHANGED', $null, 'User')
        if ($present) { Write-Host "  ok: Added $folder to your PATH (terminals already open don't see it)" }
        else { Write-Host "  ok: Took $folder off your PATH" }
    }

    # Moves the installed folder away, whole or not at all. Windows 11 moves a program that runs,
    # but doesn't delete it: opening it to write tells whether it runs.
    function Move-Installed($to) {
        try {
            foreach ($file in Get-ChildItem -LiteralPath $folder -Filter 'compote*.exe') {
                [IO.File]::Open($file.FullName, 'Open', 'ReadWrite', 'None').Close()
            }
            [IO.Directory]::Move($folder, $to)
        }
        catch { throw "$folder is in use. Close every compote that runs and every terminal in that folder, then try again. Nothing was changed." }
    }

    $parent = Split-Path -Parent $folder
    if (-not $parent) { throw "$folder is a whole drive: choose a folder." }
    $id = [IO.Path]::GetRandomFileName()
    $former = Join-Path $parent ".compote-former-$id"
    $exists = Test-Path -LiteralPath $folder

    if ($env:COMPOTE_UNINSTALL) {
        if (-not $exists) { throw "compote is not installed in $folder." }
        if (-not (Test-Compote $folder)) { throw "$folder doesn't look like compote: nothing was removed." }
        Move-Installed $former
        Remove-Item -LiteralPath $former -Recurse -Force
        Write-Host "  ok: Removed $folder"
        Set-UserPath $false
        Write-Host "  Your login, SDK and paired devices are still in $(Join-Path $env:APPDATA 'compote'), and downloads in $(Join-Path $env:LOCALAPPDATA 'sh.compote')."
        Write-Host "  Delete both folders if you don't want them any more."
        return
    }

    # Never delete what isn't ours to make room.
    if ($exists -and -not (Test-Compote $folder) -and
        ((Test-Path -LiteralPath $folder -PathType Leaf) -or (Get-ChildItem -LiteralPath $folder -Force | Select-Object -First 1))) {
        throw "$folder exists and doesn't look like compote: move it away first."
    }

    $work = Join-Path ([IO.Path]::GetTempPath()) "compote-install-$id"
    $staged = Join-Path $parent ".compote-install-$id"
    try {
        [void] (New-Item -ItemType Directory -Path $work)
        if ($env:COMPOTE_FROM) {
            $source = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($env:COMPOTE_FROM)
        } else {
            $machine = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
            if ($machine -ne 'AMD64') {
                throw "No prebuilt release for Windows on $machine (only x86_64)."
            }
            # 5.1 on an older Windows offers TLS 1.0 only.
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

            if ($env:COMPOTE_VERSION) { $tag = 'v' + ($env:COMPOTE_VERSION -replace '^v', '') }
            else {
                # GitHub redirects /releases/latest to /releases/tag/<tag>.
                try { $answer = (Invoke-WebRequest -UseBasicParsing "$releases/latest").BaseResponse }
                catch { throw "Could not reach $releases/latest: $($_.Exception.Message)" }
                $url = if ($answer.ResponseUri) { $answer.ResponseUri } else { $answer.RequestMessage.RequestUri }
                $tag = ([string] $url -split '/tag/')[-1]
                # The repository also publishes the linker and the macro server that compote downloads.
                if ($tag -notmatch '^v[0-9]') { throw "Could not find the latest compote at $releases. Choose a version there, and set COMPOTE_VERSION to it." }
            }
            $name = "compote-$($tag.Substring(1))-windows-x86_64"
            $base = "$releases/download/$tag"
            Write-Host "Installing compote $tag for Windows x86_64"

            $sums = Join-Path $work 'SHA256SUMS'
            try { Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile $sums }
            catch { throw "Could not download $base/SHA256SUMS: is $tag a compote release? See $releases" }
            $expected = $null
            foreach ($line in [IO.File]::ReadAllLines($sums)) {
                if ($line -match '^([0-9a-fA-F]{64})\s+\*?(\S+)$' -and $Matches[2] -eq "$name.zip") { $expected = $Matches[1]; break }
            }
            if (-not $expected) { throw "SHA256SUMS of $tag lists no $name.zip. Nothing was installed." }

            $archive = Join-Path $work "$name.zip"
            try { Invoke-WebRequest -UseBasicParsing "$base/$name.zip" -OutFile $archive }
            catch { throw "Could not download $base/$name.zip: $($_.Exception.Message) Nothing was installed." }
            # Not Get-FileHash nor Expand-Archive: 5.1 doesn't find them when started from PowerShell 7.
            $sha256 = [Security.Cryptography.SHA256]::Create()
            $stream = [IO.File]::OpenRead($archive)
            try { $actual = [BitConverter]::ToString($sha256.ComputeHash($stream)) -replace '-', '' }
            finally { $stream.Close(); $sha256.Dispose() }
            if ($actual -ne $expected) {
                throw "Checksum mismatch for $name.zip: SHA256SUMS says $expected, the download is $($actual.ToLower()). Nothing was installed."
            }
            Write-Host "  ok: Checked $name.zip against SHA256SUMS"
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [IO.Compression.ZipFile]::ExtractToDirectory($archive, (Join-Path $work 'unpacked'))
            $source = Join-Path (Join-Path $work 'unpacked') $name
        }

        if (-not (Test-Compote $source)) { throw "$source holds no compote. Nothing was installed." }
        # Before the installed one goes: a compote that doesn't start here replaces nothing.
        $printed = try { & (Join-Path $source 'compote.exe') --version } catch { $null }
        if (-not $printed -or $LASTEXITCODE -ne 0) { throw "This compote doesn't start on this system. Nothing was installed." }

        # Swap the new folder in whole: never half of each version, nor a file of the former one.
        [void] (New-Item -ItemType Directory -Force -Path $parent)
        Copy-Item -LiteralPath $source -Destination $staged -Recurse
        if ($exists) { Move-Installed $former }
        try { [IO.Directory]::Move($staged, $folder) }
        catch {
            if ($exists) { [IO.Directory]::Move($former, $folder) }
            throw
        }
        Write-Host "  ok: Installed $printed to $folder"
    } finally {
        foreach ($left in $work, $staged, $former) {
            if ((Test-Path -LiteralPath $left) -and (Test-Path -LiteralPath $folder)) {
                Remove-Item -LiteralPath $left -Recurse -Force -ErrorAction SilentlyContinue
            }
        }
        if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue }
        if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged -Recurse -Force -ErrorAction SilentlyContinue }
    }

    Set-UserPath $true
    if (@($env:Path -split ';' | ForEach-Object { $_.TrimEnd('\') }) -notcontains $folder) {
        if ($env:COMPOTE_NO_PATH) { Write-Host "  warning: $folder is not in your PATH." }
        else { $env:Path = "$env:Path;$folder" }
    }
    $found = Get-Command compote -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($found -and $found.Source -ne (Join-Path $folder 'compote.exe')) {
        Write-Host "  warning: The command compote is still another one: $($found.Source)"
    }

    Write-Host @'
Next steps
  1. Download Xcode.xip in a browser, from https://developer.apple.com/download/all/?q=Xcode
  2. Set compote up:              compote setup
     It installs Swift, offers the Microsoft files Swift needs, logs in with your Apple ID
     and installs the iOS SDK from Xcode.xip.
  3. Check your setup:            compote doctor
  4. Create and run an app:       compote new Hello; cd Hello; compote dev
'@
}

Install-Compote
