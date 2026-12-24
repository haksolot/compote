# Tests get.ps1 against a fake release served on localhost: no network needed.
#
#   .\scripts\test-get.ps1
#
# Each case runs `irm <address>/get.ps1 | iex` in a new Windows PowerShell 5.1, and in PowerShell 7
# when there is one, and checks what the user would see: the exit status, the output, and what
# landed in the folder.
#
# That line is in a script file, not in the arguments of PowerShell: Microsoft Defender takes
# `powershell -Command "irm ... | iex"` for a trojan (Commando.B!ml) and at times refuses to start it.
# A user types the line in a terminal, which starts nothing.
#
# PATH, in the registry, is touched only on GitHub's runners, or with COMPOTE_TEST_PATH=1. Needs
# Python 3.
param([string[]] $Shells = (@('powershell.exe') + @(if (Get-Command pwsh -ErrorAction SilentlyContinue) { 'pwsh' })))
$ErrorActionPreference = 'Stop'
$work = Join-Path ([IO.Path]::GetTempPath()) "compote test $([IO.Path]::GetRandomFileName())"  # with spaces
$site = Join-Path $work 'site'
[void] (New-Item -ItemType Directory -Path $site)
Copy-Item (Join-Path $PSScriptRoot 'get.ps1') $site
$script:failures = 0
$script:count = 0

function Write-Result([bool] $good, [string] $what) {
    $script:count++
    if ($good) { Write-Host "  ok: $what" }
    else {
        $script:failures++
        Write-Host "  FAILED: $what (exit $script:status, installed '$(Get-Installed)')"
        $script:out | ForEach-Object { Write-Host "      | $_" }
    }
}

# --- The fake release site ------------------------------------------------------------

# A program that prints the VERSION file beside it, and with `wait`, runs until it is killed.
# Only 5.1 compiles one.
$fake = Join-Path $work 'fake.exe'
$source = @'
public static class Fake {
    public static int Main(string[] args) {
        if (args.Length > 0 && args[0] == "wait") System.Threading.Thread.Sleep(60000);
        string version = System.IO.File.ReadAllText(System.IO.Path.Combine(System.AppDomain.CurrentDomain.BaseDirectory, "VERSION"));
        if (version == "broken") return 3;
        System.Console.WriteLine("compote " + version);
        return 0;
    }
}
'@
$env:FAKE_SOURCE = $source; $env:FAKE_EXE = $fake
powershell.exe -NoProfile -Command 'Add-Type -TypeDefinition $env:FAKE_SOURCE -OutputType ConsoleApplication -OutputAssembly $env:FAKE_EXE'
if (-not (Test-Path -LiteralPath $fake)) { throw 'the fake program was not compiled' }

function Get-Sum($path) {
    $sha256 = [Security.Cryptography.SHA256]::Create()
    ([BitConverter]::ToString($sha256.ComputeHash([IO.File]::ReadAllBytes($path))) -replace '-', '').ToLower()
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
# An archive laid out like build-release.sh's, and its SHA256SUMS.
function New-Release([string] $version, [string] $prints = "v$version") {
    $name = "compote-$version-windows-x86_64"
    $stage = Join-Path $work "stage\$name"
    $download = Join-Path $site "download\v$version"
    [void] (New-Item -ItemType Directory -Force -Path $stage, $download)
    foreach ($file in 'compote.exe', 'compote-device.exe', 'compote-adi.exe') { Copy-Item -LiteralPath $fake -Destination (Join-Path $stage $file) }
    [IO.File]::WriteAllText((Join-Path $stage 'VERSION'), $prints)
    $zip = Join-Path $download "$name.zip"
    [IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, 'Optimal', $true)
    [IO.File]::WriteAllText((Join-Path $download 'SHA256SUMS'), ('0' * 64) + "  compote-$version-linux-x86_64.tar.gz`n$(Get-Sum $zip)  $name.zip`n")
    $zip
}
[void] (New-Release '0.2.0')
[void] (New-Release '0.3.0')
$zip = New-Release '0.4.0'                         # one byte more than what was published
[IO.File]::WriteAllBytes($zip, [IO.File]::ReadAllBytes($zip) + [byte] 0)
[void] (New-Release '0.5.0')                       # no line for Windows
$sums = Join-Path $site 'download\v0.5.0\SHA256SUMS'
[IO.File]::WriteAllText($sums, ([IO.File]::ReadAllLines($sums)[0] + "`n"))
[void] (New-Release '0.6.0')                       # the server cuts it, see below
[void] (New-Release '0.7.0' 'broken')              # doesn't start

[IO.File]::WriteAllText((Join-Path $work 'server.py'), @'
import http.server, os, sys

class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/quit":
            os._exit(0)
        elif self.path == "/latest":
            self.send_response(302)
            self.send_header("Location", "/tag/v0.3.0")
            self.end_headers()
        elif self.path.startswith("/tag/"):
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"release page")
        elif self.path.endswith("0.6.0-windows-x86_64.zip"):
            data = open("." + self.path, "rb").read()
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data[:len(data) // 2])
        else:
            super().do_GET()
    def log_message(self, *args):
        pass

os.chdir(sys.argv[1])
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
with open(sys.argv[2] + ".part", "w") as port:
    port.write(str(server.server_address[1]))
os.rename(sys.argv[2] + ".part", sys.argv[2])
server.serve_forever()
'@)
$port = Join-Path $work 'port'
$server = Start-Process python -PassThru -WindowStyle Hidden -ArgumentList '-I', "`"$work\server.py`"", "`"$site`"", "`"$port`""

# --- Running get.ps1 ------------------------------------------------------------------

function Get-Installed { try { & (Join-Path $script:folder 'compote.exe') --version } catch { 'nothing' } }

$line = Join-Path $work 'line.ps1'

# Runs get.ps1 with these variables; sets $status and $out.
function Invoke-Get([hashtable] $variables = @{}) {
    $all = @{ COMPOTE_RELEASES_URL = $url; COMPOTE_INSTALL_DIR = $script:folder; COMPOTE_NO_PATH = '1' }
    foreach ($name in $variables.Keys) { $all[$name] = $variables[$name] }
    foreach ($name in $all.Keys) { Set-Item "env:$name" $all[$name] }
    try {
        $ErrorActionPreference = 'Continue'
        $script:out = & $script:shell -NoProfile -ExecutionPolicy Bypass -File $line 2>&1 | ForEach-Object { "$_" }
        $script:status = $LASTEXITCODE
    } finally { foreach ($name in $all.Keys) { Remove-Item "env:$name" -ErrorAction SilentlyContinue } }
}
function Test-Said([string] $words) { (($script:out -join ' ') -replace '\s+', ' ') -match $words }
# Nothing of ours beside the folder, whatever happened.
function Test-Clean { -not (Get-ChildItem -LiteralPath (Split-Path -Parent $script:folder) -Force -Filter '.compote-*' -ErrorAction SilentlyContinue) }
function Test-Refused([string] $what, [string] $words, [string] $installed = 'nothing') {
    Write-Result ($status -ne 0 -and (Get-Installed) -eq $installed -and (Test-Said $words) -and (Test-Clean)) $what
}

try {
    foreach ($try in 1..100) { if (Test-Path -LiteralPath $port) { break }; Start-Sleep -Milliseconds 100 }
    $url = "http://127.0.0.1:$([IO.File]::ReadAllText($port))"
    [IO.File]::WriteAllText($line, "irm $url/get.ps1 | iex")
    foreach ($script:shell in $Shells) {
        Write-Host "get.ps1 in $shell"
        $script:folder = Join-Path $work "$shell home\Programs\compote"

        foreach ($case in @(
                @('refuses a version that does not exist', '9.9.9', 'is v9.9.9 a compote release'),
                @('refuses an archive that does not match SHA256SUMS', '0.4.0', 'Checksum mismatch'),
                @('refuses an archive SHA256SUMS does not list', '0.5.0', 'SHA256SUMS of v0.5.0 lists no'),
                @('refuses a download cut short', '0.6.0', 'Checksum mismatch|Could not download'),
                @('refuses a compote that does not start', '0.7.0', "doesn't start on this system"))) {
            Invoke-Get @{ COMPOTE_VERSION = $case[1] }
            Test-Refused $case[0] $case[2]
        }

        Invoke-Get @{ COMPOTE_VERSION = 'v0.2.0' }
        Write-Result ($status -eq 0 -and (Get-Installed) -eq 'compote v0.2.0' -and (Test-Clean)) 'installs the version asked for, in a path with spaces'
        Write-Result ((Test-Said 'compote setup') -and (Test-Said 'is not in your PATH')) 'prints the next steps, and that PATH was left alone'
        Invoke-Get @{ COMPOTE_VERSION = '0.4.0' }
        Test-Refused 'a refused upgrade keeps the installed version' 'Checksum mismatch' 'compote v0.2.0'

        [IO.File]::WriteAllText((Join-Path $folder 'stale-file'), '')
        $running = Start-Process (Join-Path $folder 'compote.exe') -ArgumentList wait -PassThru -WindowStyle Hidden
        Invoke-Get
        $stale = Test-Path -LiteralPath (Join-Path $folder 'stale-file')
        Stop-Process -Id $running.Id; $running.WaitForExit()
        Write-Result ($stale) 'an upgrade while compote runs loses no file'
        Test-Refused 'an upgrade while compote runs says to close it' 'is in use' 'compote v0.2.0'

        Invoke-Get
        Write-Result ($status -eq 0 -and (Get-Installed) -eq 'compote v0.3.0' -and (Test-Clean) -and
            -not (Test-Path -LiteralPath (Join-Path $folder 'stale-file'))) 'an upgrade to the latest leaves no file of the former version'
        Invoke-Get
        Write-Result ($status -eq 0 -and (Get-Installed) -eq 'compote v0.3.0' -and (Test-Clean)) 'a second run changes nothing'

        Invoke-Get @{ COMPOTE_UNINSTALL = '1' }
        Write-Result ($status -eq 0 -and -not (Test-Path -LiteralPath $folder) -and (Test-Clean) -and (Test-Said 'login, SDK')) 'uninstalls, and says what it leaves'
        Invoke-Get @{ COMPOTE_UNINSTALL = '1' }
        Test-Refused 'says when there is nothing to uninstall' 'is not installed'

        [void] (New-Item -ItemType Directory -Path $folder)
        [IO.File]::WriteAllText((Join-Path $folder 'thesis.txt'), 'mine')
        foreach ($variables in @{}, @{ COMPOTE_UNINSTALL = '1' }) {
            Invoke-Get $variables
            Test-Refused "leaves a folder that is not compote's alone $(if ($variables.Count) { '(uninstall)' })" "doesn't look like compote"
        }
        Write-Result (Test-Path -LiteralPath (Join-Path $folder 'thesis.txt')) 'and its files too'
        Remove-Item -LiteralPath $folder -Recurse

        Invoke-Get @{ COMPOTE_FROM = (Join-Path $work 'stage\compote-0.2.0-windows-x86_64') }
        Write-Result ($status -eq 0 -and (Get-Installed) -eq 'compote v0.2.0') 'installs from a folder, as install.ps1 does'

        if ($env:GITHUB_ACTIONS -or $env:COMPOTE_TEST_PATH) {
            function Get-RawPath {
                $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
                try { [string] $key.GetValue('Path', '', 'DoNotExpandEnvironmentNames') } finally { $key.Close() }
            }
            $before = Get-RawPath
            Invoke-Get @{ COMPOTE_NO_PATH = '' }
            Invoke-Get @{ COMPOTE_NO_PATH = '' }
            Write-Result (@((Get-RawPath) -split ';' -eq $folder).Count -eq 1) 'adds its folder to PATH once'
            Invoke-Get @{ COMPOTE_NO_PATH = ''; COMPOTE_UNINSTALL = '1' }
            Write-Result ((Get-RawPath).Trim(';') -eq $before.Trim(';')) 'an uninstall gives PATH back as it was'
        }
    }
} finally {
    # Asked to quit, not killed: `python` may be a launcher whose child is the server.
    if ($url) { try { [void] (Invoke-WebRequest -UseBasicParsing "$url/quit") } catch { $null = $_ } }
    if (-not $server.WaitForExit(5000)) { Stop-Process -Id $server.Id }
    Remove-Item -LiteralPath $work -Recurse -Force
}
if ($failures) { Write-Host "$failures of $count failed"; exit 1 }
Write-Host "all $count passed"
