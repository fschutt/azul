# install.ps1: installs one program of Azlin from a signed manifest. No administrator rights.
#
#   irm ci.azlin.io/install.sh | iex       installs azci
#   irm proxy.azlin.io/install.sh | iex    installs azproxy
#
# The server answers PowerShell with this file and fills in the program that its host stands for
# (hosts.json). This file is a template: fill.sh writes the release key, the check of the helper and
# the program into a copy of it. It does the same five steps as install.sh and trusts the same chain:
# the TLS connection to the host that served this script, then the SHA-256 of the check tool and the
# public key written in this script, then the signed manifest (azlin-crypto, suite 3: Ed25519 and
# ML-DSA-87, both must be good), then the SHA-256 of the program.
# The manifest has a line "serial N" inside the signed text. The script writes N to a file next to the
# program (.<program>.serial) after the install, and refuses a manifest with a LOWER serial (a rollback
# is a new manifest with a higher serial that points at the older program). A manifest without a serial
# installs only where no serial file exists. What is NOT protected: a FRESH install (no serial file yet)
# can still be handed an old signed manifest; that needs an expiry date, which is not in version 1.
#
# Settings by environment (all optional): AZLIN_INSTALL_SOURCE (a folder, or an https address; the
# default is the folder of this script when it holds <program>\manifest, else the tools host),
# AZLIN_INSTALL_DIR (default %LOCALAPPDATA%\Programs\azlin), AZLIN_INSTALL_PROGRAM,
# AZLIN_INSTALL_PLATFORM (for a test).
#
# Exit status (the same as install.sh): 0 installed; 1 an unexpected failure; 2 this system or this
# copy of the script cannot install; 3 a download failed; 4 a check (signature, SHA-256, size, manifest,
# serial) failed and nothing was installed;
# 5 the program could not be put in place. Started with iex, the script does not close your window:
# it sets $LASTEXITCODE and returns. Its names all start with Azlin so that they do not meet yours.

$AzlinProgram = if ($env:AZLIN_INSTALL_PROGRAM) { $env:AZLIN_INSTALL_PROGRAM } else { '__PROGRAM__' }
$AzlinPublicKey = '__PUBLIC_KEY__'
$AzlinToolsSource = '__TOOLS_SOURCE__'
$AzlinTestKeyNote = '__TEST_KEY_NOTE__'
$AzlinKeyId = '__KEY_ID__'
$AzlinSteps = 5
$script:AzlinStep = 0
$script:AzlinCode = 0

function Write-AzlinNote([string]$Text) { Write-Host $Text }
function Write-AzlinStep([string]$Text) { $script:AzlinStep = $script:AzlinStep + 1; Write-Host ('[{0}/{1}] {2}' -f $script:AzlinStep, $AzlinSteps, $Text) }
function Stop-AzlinInstall([int]$ExitCode, [string]$Text) { throw ('AZLIN:{0}:{1}' -f $ExitCode, $Text) }

function Get-AzlinSha256([string]$Path) { return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLower() }

# A serial is 1 to 20 digits; two serials are compared as numbers, however long they are.
function Test-AzlinSerial([string]$Text) { return ($Text -cmatch '^[0-9]{1,20}\z') }
function Test-AzlinSerialLess([string]$Left, [string]$Right) {
  $lo = $Left.TrimStart('0')
  if ($lo.Length -eq 0) { $lo = '0' }
  $hi = $Right.TrimStart('0')
  if ($hi.Length -eq 0) { $hi = '0' }
  if ($lo.Length -ne $hi.Length) { return ($lo.Length -lt $hi.Length) }
  return ([string]::CompareOrdinal($lo, $hi) -lt 0)
}

function Get-AzlinFile([string]$Source, [string]$Name, [string]$Dest) {
  if ($Source.StartsWith('https://')) {
    try {
      Invoke-WebRequest -Uri ($Source + '/' + $Name) -OutFile $Dest -UseBasicParsing
    } catch {
      Stop-AzlinInstall 3 ('download failed: ' + $Source + '/' + $Name + ': ' + $_.Exception.Message)
    }
  } else {
    $from = Join-Path $Source $Name
    if (-not (Test-Path -LiteralPath $from -PathType Leaf)) { Stop-AzlinInstall 3 ('not in the local source: ' + $from) }
    Copy-Item -LiteralPath $from -Destination $Dest
  }
}

function Install-Azlin {
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'
  $tmp = $null
  try {
    if ($AzlinProgram -like '__*') { Stop-AzlinInstall 2 'this is the template of the script: the server fills in the program, or set AZLIN_INSTALL_PROGRAM' }
    if ($AzlinProgram -cnotmatch '^[a-z0-9-]+$') { Stop-AzlinInstall 2 ("the program name '" + $AzlinProgram + "' is not a name of a program") }
    if (($AzlinPublicKey -like '__*') -or ($AzlinPublicKey -notmatch '^[0-9a-fA-F]+$')) { Stop-AzlinInstall 2 'this copy of the script has no release key (it is a template)' }
    # The first line says which key this script holds: its id, to compare with the id the owner publishes, and when it is
    # a test key (fill.sh with AZLIN_FILL_TEST_KEY=1) that it is one.
    if ($AzlinTestKeyNote) { Write-AzlinNote ('azlin install: ' + $AzlinTestKeyNote + ' (key id ' + $AzlinKeyId + ')') } else { Write-AzlinNote ('azlin install: release key id ' + $AzlinKeyId) }
    try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }

    # step 1: the system
    $unixHost = ($PSVersionTable['Platform'] -eq 'Unix')
    if ($env:AZLIN_INSTALL_PLATFORM) {
      $platform = $env:AZLIN_INSTALL_PLATFORM
    } else {
      if ($unixHost) { Stop-AzlinInstall 2 'this is not Windows: use install.sh in a shell' }
      $machine = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
      if ($machine -eq 'AMD64') { $platform = 'x86_64-windows' }
      elseif ($machine -eq 'ARM64') { $platform = 'aarch64-windows' }
      else { Stop-AzlinInstall 2 ('unsupported processor: ' + $machine) }
    }
    Write-AzlinStep ('system: ' + $platform)
    $verifySha = switch ($platform) {
      'x86_64-windows' { '__VERIFY_SHA256_x86_64_windows__' }
      'aarch64-windows' { '__VERIFY_SHA256_aarch64_windows__' }
      'x86_64-linux' { '__VERIFY_SHA256_x86_64_linux__' }
      'aarch64-linux' { '__VERIFY_SHA256_aarch64_linux__' }
      'x86_64-macos' { '__VERIFY_SHA256_x86_64_macos__' }
      'aarch64-macos' { '__VERIFY_SHA256_aarch64_macos__' }
      default { Stop-AzlinInstall 2 ('unsupported system and processor: ' + $platform) }
    }
    if ($verifySha -eq 'none') { Stop-AzlinInstall 2 ('there is no signed install for ' + $platform + ' yet') }
    if (($verifySha -like '__*') -or ($verifySha -cnotmatch '^[0-9a-f]+$')) { Stop-AzlinInstall 2 ('this copy of the script has no check tool for ' + $platform + ' (it is a template)') }
    $onWindows = $platform.EndsWith('-windows')

    # where the files come from
    $source = $env:AZLIN_INSTALL_SOURCE
    if (-not $source) {
      $here = $null
      if ($PSCommandPath) { $here = Split-Path -Parent $PSCommandPath }
      if ($here -and (Test-Path -LiteralPath (Join-Path (Join-Path $here $AzlinProgram) 'manifest') -PathType Leaf)) { $source = $here } else { $source = $AzlinToolsSource }
    }
    if ($source.StartsWith('file://')) { $source = $source.Substring(7) }
    if (-not ($source.StartsWith('https://') -or [System.IO.Path]::IsPathRooted($source))) {
      Stop-AzlinInstall 2 ('the source must be an https address or a folder with a full path: ' + $source)
    }

    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ('azlin-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    $exe = if ($onWindows) { '.exe' } else { '' }

    # step 2: the manifest and the check tool
    Write-AzlinStep ('fetching the manifest of ' + $AzlinProgram + ' and the check tool')
    $manifestPath = Join-Path $tmp 'manifest'
    $sigPath = Join-Path $tmp 'manifest.sig'
    $verifyPath = Join-Path $tmp ('azlin-verify' + $exe)
    Get-AzlinFile $source ($AzlinProgram + '/manifest') $manifestPath
    Get-AzlinFile $source ($AzlinProgram + '/manifest.sig') $sigPath
    Get-AzlinFile $source ('azlin-verify-' + $platform + $exe) $verifyPath

    # step 3: the check tool, then the signature
    Write-AzlinStep 'checking the check tool and the signature of the manifest'
    $got = Get-AzlinSha256 $verifyPath
    if ($got -ne $verifySha) { Stop-AzlinInstall 4 ('azlin-verify-' + $platform + $exe + ' has the sha256 ' + $got + ', this script expects ' + $verifySha) }
    if ($unixHost) { & chmod 755 $verifyPath }
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $verifyPath
    $start.Arguments = $AzlinPublicKey + ' "' + $manifestPath + '" "' + $sigPath + '"'
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    try { $verifyProcess = [System.Diagnostics.Process]::Start($start) } catch { Stop-AzlinInstall 2 ('cannot run the check tool: ' + $_.Exception.Message) }
    $verifyOut = $verifyProcess.StandardOutput.ReadToEnd()
    $verifyErr = $verifyProcess.StandardError.ReadToEnd()
    $verifyProcess.WaitForExit()
    if ($verifyProcess.ExitCode -ne 0) {
      $firstLine = ($verifyErr -split "`n")[0].Trim()
      Stop-AzlinInstall 4 ('the signature of the manifest is not good: ' + $firstLine)
    }

    # the manifest is signed: now it can be read
    $lines = [System.IO.File]::ReadAllLines($manifestPath)
    if ($lines.Count -lt 1 -or $lines[0].TrimEnd() -ne 'azlin-install-manifest 1') { Stop-AzlinInstall 4 'the manifest has an unknown format' }
    $manifestProgram = $null; $version = $null; $next = $null; $entry = $null; $manifestSerial = $null
    foreach ($line in $lines) {
      $words = $line.TrimEnd() -split ' '
      if ($words[0] -eq 'program' -and $null -eq $manifestProgram) { $manifestProgram = $words[1] }
      elseif ($words[0] -eq 'version' -and $null -eq $version) { $version = $words[1] }
      elseif ($words[0] -eq 'serial' -and $null -eq $manifestSerial) { if ($words.Count -eq 2) { $manifestSerial = $words[1] } else { $manifestSerial = 'bad' } }
      elseif ($words[0] -eq 'next' -and $null -eq $next) { $next = $line.TrimEnd().Substring(4).TrimStart() }
      elseif ($words[0] -eq 'file' -and $words.Count -ge 5 -and $words[1] -eq $platform -and $null -eq $entry) { $entry = $words }
    }
    if ($manifestProgram -ne $AzlinProgram) { Stop-AzlinInstall 4 ("the manifest is for '" + $manifestProgram + "', not for '" + $AzlinProgram + "'") }
    if (-not $version -or $version -notmatch '^[0-9A-Za-z._+-]+$') { Stop-AzlinInstall 4 'the manifest has no usable version' }
    if (-not $next) { $next = $AzlinProgram + ' --help' }
    if ($next -notmatch '^[\x20-\x7E]+$') { Stop-AzlinInstall 4 'the next command in the manifest has characters that are not text' }
    if ($null -eq $entry) { Stop-AzlinInstall 2 ('there is no build of ' + $AzlinProgram + ' for ' + $platform + ' yet') }
    $file = $entry[2]; $wantSha = $entry[3]; $wantSize = $entry[4]
    if ($file -notmatch '^[^/\\.][^/\\]*$') { Stop-AzlinInstall 4 ('the manifest names a file that is not a plain name: ' + $file) }
    if ($wantSha -cnotmatch '^[0-9a-f]{64}$') { Stop-AzlinInstall 4 'the manifest has a sha256 that is not 64 hex digits' }
    if ($wantSize -notmatch '^[0-9]+$') { Stop-AzlinInstall 4 'the manifest has a size that is not a number' }

    # where it goes, and the serial of what is installed there
    if ($env:AZLIN_INSTALL_DIR) {
      $destDir = $env:AZLIN_INSTALL_DIR
    } else {
      if (-not $env:LOCALAPPDATA) { Stop-AzlinInstall 2 'LOCALAPPDATA is not set: set AZLIN_INSTALL_DIR' }
      $destDir = Join-Path (Join-Path $env:LOCALAPPDATA 'Programs') 'azlin'
    }
    $serialFile = Join-Path $destDir ('.' + $AzlinProgram + '.serial')
    if ($null -ne $manifestSerial -and -not (Test-AzlinSerial $manifestSerial)) { Stop-AzlinInstall 4 'the manifest has a serial that is not digits (1 to 20)' }
    if (Test-Path -LiteralPath $serialFile) {
      if (-not (Test-Path -LiteralPath $serialFile -PathType Leaf)) { Stop-AzlinInstall 4 ($serialFile + ' is not a file') }
      $installedSerial = ''
      if ((Get-Item -Force -LiteralPath $serialFile).Length -le 64) { $installedSerial = [System.IO.File]::ReadAllText($serialFile).TrimEnd("`n") }
      if (-not (Test-AzlinSerial $installedSerial)) { Stop-AzlinInstall 4 ($serialFile + ' holds something else than a serial (1 to 20 digits): look at it, and move it away to install again') }
      if ($null -eq $manifestSerial) { Stop-AzlinInstall 4 ('the manifest has no serial, but ' + $AzlinProgram + ' is installed with serial ' + $installedSerial + ': a manifest without a serial installs only where no serial file exists') }
      if (Test-AzlinSerialLess $manifestSerial $installedSerial) { Stop-AzlinInstall 4 ('the manifest has serial ' + $manifestSerial + ', lower than the installed serial ' + $installedSerial + ': to go back to an older program, publish a new manifest with a higher serial that points at the older program') }
    }

    # step 4: the program
    Write-AzlinStep ('fetching ' + $AzlinProgram + ' ' + $version + ' for ' + $platform + ' and checking its sha256')
    $programPath = Join-Path $tmp 'program'
    Get-AzlinFile $source ($AzlinProgram + '/' + $file) $programPath
    $gotSize = (Get-Item -LiteralPath $programPath).Length
    if ([string]$gotSize -ne $wantSize) { Stop-AzlinInstall 4 ($file + ' has ' + $gotSize + ' bytes, the manifest says ' + $wantSize) }
    $got = Get-AzlinSha256 $programPath
    if ($got -ne $wantSha) { Stop-AzlinInstall 4 ($file + ' has the sha256 ' + $got + ', the manifest says ' + $wantSha) }

    # step 5: in place; the serial file is written last, when the program is in place and checked
    Write-AzlinStep ('installing into ' + $destDir)
    try {
      New-Item -ItemType Directory -Path $destDir -Force | Out-Null
      $staged = Join-Path $destDir ('.' + $AzlinProgram + '.new')
      Copy-Item -LiteralPath $programPath -Destination $staged -Force
      if ($unixHost) { & chmod 755 $staged }
      $final = Join-Path $destDir ($AzlinProgram + $exe)
      Move-Item -LiteralPath $staged -Destination $final -Force
    } catch {
      Stop-AzlinInstall 5 ('cannot put the program in place: ' + $_.Exception.Message)
    }
    if ($null -ne $manifestSerial) {
      try {
        $serialStaged = $serialFile + '.new'
        [System.IO.File]::WriteAllText($serialStaged, $manifestSerial + "`n")
        Move-Item -LiteralPath $serialStaged -Destination $serialFile -Force
      } catch {
        Stop-AzlinInstall 5 ('the program is in place, but ' + $serialFile + ' could not be written: ' + $_.Exception.Message)
      }
    }

    Write-AzlinNote ('Installed ' + $AzlinProgram + ' ' + $version + ': ' + $final + ' (sha256 ' + $wantSha + ')')
    $onPath = $false
    foreach ($entryPath in ($env:PATH -split [System.IO.Path]::PathSeparator)) {
      if ($entryPath.TrimEnd('\', '/') -eq $destDir.TrimEnd('\', '/')) { $onPath = $true }
    }
    if (-not $onPath) { Write-AzlinNote ($destDir + ' is not in your PATH. Add this folder to the PATH of your user.') }
    Write-AzlinNote ('Next: ' + $next)
  } catch {
    $text = $_.Exception.Message
    if ($text -match '^AZLIN:(\d+):(.*)$') {
      $script:AzlinCode = [int]$Matches[1]
      $message = $Matches[2]
    } else {
      $script:AzlinCode = 1
      $message = $text
    }
    [Console]::Error.WriteLine('azlin install: ' + $message + ' (exit ' + $script:AzlinCode + ')')
  } finally {
    if ($tmp -and (Test-Path -LiteralPath $tmp)) { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
  }
}

Install-Azlin
if ($PSCommandPath) {
  exit $script:AzlinCode
} elseif ($script:AzlinCode -ne 0) {
  $global:LASTEXITCODE = $script:AzlinCode
}
