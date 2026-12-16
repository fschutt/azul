# install.ps1 installs one Azlin program (azci or azproxy) from a signed manifest, as the current user.
#
#   irm https://ci.azlin.io/install.ps1 | iex       installs azci
#   irm https://proxy.azlin.io/install.ps1 | iex    installs azproxy
#
# This is the PowerShell version of install.sh. It runs the same five steps and keeps the same chain of trust.
# The server writes three values into the copy it serves: the program of the host, the public key of the
# release and, for each platform, the SHA-256 of the check tool azlin-verify (the program that verifies the
# signature of the manifest). The server also answers PowerShell with this file for the address /install.sh.
#
# The five steps, in order. Each one prints a line that starts with [n/5].
#   1. Detect the processor and name the platform <arch>-windows, for example x86_64-windows.
#   2. Fetch the manifest, its signature and the check tool azlin-verify into a temporary folder.
#   3. Compare the SHA-256 of azlin-verify with the one in this script and run it to verify the signature of
#      the manifest with the public key in this script. Then read the manifest and apply the serial rule.
#   4. Fetch the program for this platform and compare its size and SHA-256 with the manifest.
#   5. Copy the program into the install folder and print the next command.
#
# Changes on this machine:
# - It creates the install folder if it is missing and writes <program>.exe there. The default folder is
#   %LOCALAPPDATA%\Programs\azlin. When the manifest has a serial, it also writes the file .<program>.serial
#   in the same folder.
# - It makes a temporary folder in the temp path (%TEMP% on Windows) and removes it when the script ends.
# - It runs as the current user and needs no administrator rights.
# - It does not edit the PATH, the registry or a profile. If the install folder is not on the PATH, it prints
#   a hint.
# - It adds TLS 1.2 to the protocols that the current PowerShell session allows.
# - It runs one downloaded program, azlin-verify, which reads the public key, the manifest and the signature,
#   prints one line and contacts no one. It runs only after its SHA-256 matches the one in this script.
#   The installed program is never run.
# - Started with iex, it leaves variables and functions in the session. Their names contain Azlin, so they do
#   not clash with yours.
#
# Chain of trust:
# - TLS protects the connection to the host that served this script. Downloads are requested over https.
# - This script holds the SHA-256 of the check tool azlin-verify and the public key of the release.
# - azlin-verify checks the signature of the manifest against that public key. The signature has two parts,
#   Ed25519 and ML-DSA-87, and both must verify.
# - The signed manifest lists the SHA-256 and the size of the program, and this script compares both.
# - The download source needs no trust, because every file is checked against this script or the signed
#   manifest.
#
# Rollback protection:
# - After an install, the script stores the serial of the signed manifest ("serial N") next to the program and
#   rejects a later manifest with a lower serial, so an older signed manifest cannot replace a newer program.
# - A fresh install has no stored serial yet, so it can still be handed an old signed manifest (a manifest has
#   no expiry date).
#
# Environment variables (all optional):
# - AZLIN_INSTALL_SOURCE is an https address or a folder with a full path (a file:// prefix is accepted).
#   The default is the folder of this script when it runs as a file and holds <program>\manifest, and the
#   tools host otherwise.
# - AZLIN_INSTALL_DIR is the install folder. The default is %LOCALAPPDATA%\Programs\azlin.
# - AZLIN_INSTALL_PROGRAM is the program to install. The default is the one written into this script.
# - AZLIN_INSTALL_PLATFORM is <arch>-<os> and replaces the detected system. It is meant for tests.
# - PROCESSOR_ARCHITECTURE and PROCESSOR_ARCHITEW6432 name the processor. PATH and LOCALAPPDATA are only read.
#
# Exit status:
# - 0 means the program is installed. 1 means an unexpected failure.
# - 2 means this system or this copy cannot install (unsupported system, unfilled template).
# - 3 means a file could not be fetched. 5 means a file could not be written into the install folder.
# - 4 means a check failed (signature, SHA-256, size, manifest or serial). The install folder is unchanged.
# - A script that runs as a file ends with this status. Started with iex, it does not close your window.
#   It sets $LASTEXITCODE when the install failed and returns.

# Values that the server writes into the copy it serves, and the state of the run.
# - $AzlinProgram is the program to install. AZLIN_INSTALL_PROGRAM replaces it.
# - $AzlinPublicKey is the hex public key of the release. The manifest signature must verify against it.
# - $AzlinToolsSource is the https address that the files come from by default.
# - $AzlinTestKeyNote is empty for a release key and a short sentence for a test key.
# - $AzlinKeyId identifies the public key.
# - $AzlinSteps is the number of steps, and $script:AzlinStep counts them.
# - $script:AzlinCode is the exit status.
$AzlinProgram = if ($env:AZLIN_INSTALL_PROGRAM) { $env:AZLIN_INSTALL_PROGRAM } else { '__PROGRAM__' }
$AzlinPublicKey = '__PUBLIC_KEY__'
$AzlinToolsSource = '__TOOLS_SOURCE__'
$AzlinTestKeyNote = '__TEST_KEY_NOTE__'
$AzlinKeyId = '__KEY_ID__'
$AzlinSteps = 5
$script:AzlinStep = 0
$script:AzlinCode = 0

# Write-AzlinNote prints a message line.
function Write-AzlinNote([string]$Text) { Write-Host $Text }
# Write-AzlinStep counts a step and prints "[n/5] text".
function Write-AzlinStep([string]$Text) { $script:AzlinStep = $script:AzlinStep + 1; Write-Host ('[{0}/{1}] {2}' -f $script:AzlinStep, $AzlinSteps, $Text) }
# Stop-AzlinInstall ends the install with an exit status and a message. It throws an error, which
# Install-Azlin catches at the end.
function Stop-AzlinInstall([int]$ExitCode, [string]$Text) { throw ('AZLIN:{0}:{1}' -f $ExitCode, $Text) }

# Get-AzlinSha256 returns the SHA-256 of a file as lowercase hex.
function Get-AzlinSha256([string]$Path) { return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLower() }

# A serial is 1 to 20 digits. That can exceed integer arithmetic, so serials are compared as digit strings.
# Test-AzlinSerial succeeds when the text is 1 to 20 digits, with no other character and no trailing newline.
function Test-AzlinSerial([string]$Text) { return ($Text -cmatch '^[0-9]{1,20}\z') }
# Test-AzlinSerialLess succeeds when serial Left is lower than serial Right. It compares the length first,
# then the digits.
function Test-AzlinSerialLess([string]$Left, [string]$Right) {
  $lo = $Left.TrimStart('0')
  if ($lo.Length -eq 0) { $lo = '0' }
  $hi = $Right.TrimStart('0')
  if ($hi.Length -eq 0) { $hi = '0' }
  if ($lo.Length -ne $hi.Length) { return ($lo.Length -lt $hi.Length) }
  return ([string]::CompareOrdinal($lo, $hi) -lt 0)
}

# Get-AzlinFile copies the file Name from the source to Dest. A file that cannot be fetched ends the install
# with status 3.
# - An https source is downloaded with Invoke-WebRequest.
# - A folder source is copied.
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

# Install-Azlin runs the five steps. Its variables are local, so they do not stay in the session when the
# script runs through iex. Every failure becomes an exit status and one line on standard error.
function Install-Azlin {
  # Stop on every error and hide the progress bar.
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'
  # $tmp holds the temporary folder once it exists. The finally block at the end removes it.
  $tmp = $null
  try {
    # Reject an unfilled template, a program name that is not made of lowercase letters, digits and hyphens
    # (it goes into file names and addresses), and a copy that has no release key.
    if ($AzlinProgram -like '__*') { Stop-AzlinInstall 2 'this is the template of the script: the server fills in the program, or set AZLIN_INSTALL_PROGRAM' }
    if ($AzlinProgram -cnotmatch '^[a-z0-9-]+$') { Stop-AzlinInstall 2 ("the program name '" + $AzlinProgram + "' is not a name of a program") }
    if (($AzlinPublicKey -like '__*') -or ($AzlinPublicKey -notmatch '^[0-9a-fA-F]+$')) { Stop-AzlinInstall 2 'this copy of the script has no release key (it is a template)' }
    # Print the id of the public key first, so that a person can compare it with the published id.
    # A script that holds a test key says so in this line.
    if ($AzlinTestKeyNote) { Write-AzlinNote ('azlin install: ' + $AzlinTestKeyNote + ' (key id ' + $AzlinKeyId + ')') } else { Write-AzlinNote ('azlin install: release key id ' + $AzlinKeyId) }
    # Allow TLS 1.2 for the downloads of this session. A failure to set it is ignored.
    try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }

    # step 1: find the platform as <arch>-windows, unless AZLIN_INSTALL_PLATFORM names it.
    # PowerShell on Linux or macOS stops here and names install.sh in its message.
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
    # Select the SHA-256 that this script pins for the check tool of this platform.
    $verifySha = switch ($platform) {
      'x86_64-windows' { '__VERIFY_SHA256_x86_64_windows__' }
      'aarch64-windows' { '__VERIFY_SHA256_aarch64_windows__' }
      'x86_64-linux' { '__VERIFY_SHA256_x86_64_linux__' }
      'aarch64-linux' { '__VERIFY_SHA256_aarch64_linux__' }
      'x86_64-macos' { '__VERIFY_SHA256_x86_64_macos__' }
      'aarch64-macos' { '__VERIFY_SHA256_aarch64_macos__' }
      default { Stop-AzlinInstall 2 ('unsupported system and processor: ' + $platform) }
    }
    # Reject a platform without a signed install (the value none) and a copy that is not filled in.
    if ($verifySha -eq 'none') { Stop-AzlinInstall 2 ('there is no signed install for ' + $platform + ' yet') }
    if (($verifySha -like '__*') -or ($verifySha -cnotmatch '^[0-9a-f]+$')) { Stop-AzlinInstall 2 ('this copy of the script has no check tool for ' + $platform + ' (it is a template)') }
    $onWindows = $platform.EndsWith('-windows')

    # Choose where the files come from. The first one that applies wins:
    # - AZLIN_INSTALL_SOURCE
    # - the folder of this script, when it runs as a file and holds <program>\manifest
    # - the tools host
    $source = $env:AZLIN_INSTALL_SOURCE
    if (-not $source) {
      $here = $null
      if ($PSCommandPath) { $here = Split-Path -Parent $PSCommandPath }
      if ($here -and (Test-Path -LiteralPath (Join-Path (Join-Path $here $AzlinProgram) 'manifest') -PathType Leaf)) { $source = $here } else { $source = $AzlinToolsSource }
    }
    # A folder may be given as a file:// address.
    if ($source.StartsWith('file://')) { $source = $source.Substring(7) }
    # Accept only an https address or a folder with a full path. Plain http and relative folders are rejected.
    if (-not ($source.StartsWith('https://') -or [System.IO.Path]::IsPathRooted($source))) {
      Stop-AzlinInstall 2 ('the source must be an https address or a folder with a full path: ' + $source)
    }

    # Make the temporary folder for all downloads. Its name is random.
    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ('azlin-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    # Programs and the check tool have the suffix .exe on Windows.
    $exe = if ($onWindows) { '.exe' } else { '' }

    # step 2: fetch the manifest, its signature and the check tool for this platform.
    Write-AzlinStep ('fetching the manifest of ' + $AzlinProgram + ' and the check tool')
    $manifestPath = Join-Path $tmp 'manifest'
    $sigPath = Join-Path $tmp 'manifest.sig'
    $verifyPath = Join-Path $tmp ('azlin-verify' + $exe)
    Get-AzlinFile $source ($AzlinProgram + '/manifest') $manifestPath
    Get-AzlinFile $source ($AzlinProgram + '/manifest.sig') $sigPath
    Get-AzlinFile $source ('azlin-verify-' + $platform + $exe) $verifyPath

    # step 3: the check tool must match the SHA-256 in this script before it runs. This protects against a
    # replaced check tool, which could report any signature as valid.
    Write-AzlinStep 'checking the check tool and the signature of the manifest'
    $got = Get-AzlinSha256 $verifyPath
    if ($got -ne $verifySha) { Stop-AzlinInstall 4 ('azlin-verify-' + $platform + $exe + ' has the sha256 ' + $got + ', this script expects ' + $verifySha) }
    if ($unixHost) { & chmod 755 $verifyPath }
    # Run the check tool with the public key, the manifest and the signature, and read its output.
    # - A tool that cannot start ends the install with status 2.
    # - A non-zero exit status of the tool means the signature did not verify, and the manifest is not read.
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

    # The signature verified, so the manifest can be read. Each field is checked before it is used.
    # The first line must name the manifest format.
    $lines = [System.IO.File]::ReadAllLines($manifestPath)
    if ($lines.Count -lt 1 -or $lines[0].TrimEnd() -ne 'azlin-install-manifest 1') { Stop-AzlinInstall 4 'the manifest has an unknown format' }
    # Read the first program, version, serial and next lines, and the file line of this platform.
    $manifestProgram = $null; $version = $null; $next = $null; $entry = $null; $manifestSerial = $null
    foreach ($line in $lines) {
      $words = $line.TrimEnd() -split ' '
      if ($words[0] -eq 'program' -and $null -eq $manifestProgram) { $manifestProgram = $words[1] }
      elseif ($words[0] -eq 'version' -and $null -eq $version) { $version = $words[1] }
      elseif ($words[0] -eq 'serial' -and $null -eq $manifestSerial) { if ($words.Count -eq 2) { $manifestSerial = $words[1] } else { $manifestSerial = 'bad' } }
      elseif ($words[0] -eq 'next' -and $null -eq $next) { $next = $line.TrimEnd().Substring(4).TrimStart() }
      elseif ($words[0] -eq 'file' -and $words.Count -ge 5 -and $words[1] -eq $platform -and $null -eq $entry) { $entry = $words }
    }
    # The manifest must be for this program, so a signed manifest of another program is rejected.
    if ($manifestProgram -ne $AzlinProgram) { Stop-AzlinInstall 4 ("the manifest is for '" + $manifestProgram + "', not for '" + $AzlinProgram + "'") }
    # The version is printed, so it may hold only letters, digits and the characters . _ + -
    if (-not $version -or $version -notmatch '^[0-9A-Za-z._+-]+$') { Stop-AzlinInstall 4 'the manifest has no usable version' }
    # The next command is printed at the end. It must be printable text, with no terminal control codes.
    if (-not $next) { $next = $AzlinProgram + ' --help' }
    if ($next -notmatch '^[\x20-\x7E]+$') { Stop-AzlinInstall 4 'the next command in the manifest has characters that are not text' }
    # A manifest without a file line for this platform has no build for it.
    if ($null -eq $entry) { Stop-AzlinInstall 2 ('there is no build of ' + $AzlinProgram + ' for ' + $platform + ' yet') }
    $file = $entry[2]; $wantSha = $entry[3]; $wantSize = $entry[4]
    # The file name must have no slash and no leading dot, so it cannot refer to another path.
    if ($file -notmatch '^[^/\\.][^/\\]*$') { Stop-AzlinInstall 4 ('the manifest names a file that is not a plain name: ' + $file) }
    # The SHA-256 must be 64 lowercase hex digits, and the size must be digits.
    if ($wantSha -cnotmatch '^[0-9a-f]{64}$') { Stop-AzlinInstall 4 'the manifest has a sha256 that is not 64 hex digits' }
    if ($wantSize -notmatch '^[0-9]+$') { Stop-AzlinInstall 4 'the manifest has a size that is not a number' }

    # Choose the install folder. AZLIN_INSTALL_DIR replaces the default, %LOCALAPPDATA%\Programs\azlin.
    if ($env:AZLIN_INSTALL_DIR) {
      $destDir = $env:AZLIN_INSTALL_DIR
    } else {
      if (-not $env:LOCALAPPDATA) { Stop-AzlinInstall 2 'LOCALAPPDATA is not set: set AZLIN_INSTALL_DIR' }
      $destDir = Join-Path (Join-Path $env:LOCALAPPDATA 'Programs') 'azlin'
    }
    # Name the serial file, and check the serial of the manifest (a line "serial N", or none).
    # A serial that is not 1 to 20 digits is rejected.
    $serialFile = Join-Path $destDir ('.' + $AzlinProgram + '.serial')
    if ($null -ne $manifestSerial -and -not (Test-AzlinSerial $manifestSerial)) { Stop-AzlinInstall 4 'the manifest has a serial that is not digits (1 to 20)' }
    # Compare with the serial of the installed program, when there is one. This protects against an older
    # signed manifest replacing a newer program.
    # - A serial file that is not a regular file, or that holds no serial, is rejected and left as it is.
    # - A manifest without a serial is rejected where a serial file exists.
    # - A manifest with a lower serial is rejected.
    if (Test-Path -LiteralPath $serialFile) {
      if (-not (Test-Path -LiteralPath $serialFile -PathType Leaf)) { Stop-AzlinInstall 4 ($serialFile + ' is not a file') }
      $installedSerial = ''
      if ((Get-Item -Force -LiteralPath $serialFile).Length -le 64) { $installedSerial = [System.IO.File]::ReadAllText($serialFile).TrimEnd("`n") }
      if (-not (Test-AzlinSerial $installedSerial)) { Stop-AzlinInstall 4 ($serialFile + ' holds something else than a serial (1 to 20 digits): look at it, and move it away to install again') }
      if ($null -eq $manifestSerial) { Stop-AzlinInstall 4 ('the manifest has no serial, but ' + $AzlinProgram + ' is installed with serial ' + $installedSerial + ': a manifest without a serial installs only where no serial file exists') }
      if (Test-AzlinSerialLess $manifestSerial $installedSerial) { Stop-AzlinInstall 4 ('the manifest has serial ' + $manifestSerial + ', lower than the installed serial ' + $installedSerial + ': to go back to an older program, publish a new manifest with a higher serial that points at the older program') }
    }

    # step 4: fetch the program and compare its size and SHA-256 with the manifest. A damaged or replaced file
    # fails here, before anything is installed.
    Write-AzlinStep ('fetching ' + $AzlinProgram + ' ' + $version + ' for ' + $platform + ' and checking its sha256')
    $programPath = Join-Path $tmp 'program'
    Get-AzlinFile $source ($AzlinProgram + '/' + $file) $programPath
    $gotSize = (Get-Item -LiteralPath $programPath).Length
    if ([string]$gotSize -ne $wantSize) { Stop-AzlinInstall 4 ($file + ' has ' + $gotSize + ' bytes, the manifest says ' + $wantSize) }
    $got = Get-AzlinSha256 $programPath
    if ($got -ne $wantSha) { Stop-AzlinInstall 4 ($file + ' has the sha256 ' + $got + ', the manifest says ' + $wantSha) }

    # step 5: put the program in place. It is copied under a .new name in the install folder and then
    # renamed, so the final name never holds a half-written program.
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
    # The serial file is written last, after the program is in place, again under a .new name and then
    # renamed. A failed install therefore does not raise the stored serial.
    if ($null -ne $manifestSerial) {
      try {
        $serialStaged = $serialFile + '.new'
        [System.IO.File]::WriteAllText($serialStaged, $manifestSerial + "`n")
        Move-Item -LiteralPath $serialStaged -Destination $serialFile -Force
      } catch {
        Stop-AzlinInstall 5 ('the program is in place, but ' + $serialFile + ' could not be written: ' + $_.Exception.Message)
      }
    }

    # Report the result and print the next command from the manifest.
    # The script only checks the PATH and prints a hint. It does not change the PATH or a profile.
    Write-AzlinNote ('Installed ' + $AzlinProgram + ' ' + $version + ': ' + $final + ' (sha256 ' + $wantSha + ')')
    $onPath = $false
    foreach ($entryPath in ($env:PATH -split [System.IO.Path]::PathSeparator)) {
      if ($entryPath.TrimEnd('\', '/') -eq $destDir.TrimEnd('\', '/')) { $onPath = $true }
    }
    if (-not $onPath) { Write-AzlinNote ($destDir + ' is not in your PATH. Add this folder to the PATH of your user.') }
    Write-AzlinNote ('Next: ' + $next)
  } catch {
    # An error from Stop-AzlinInstall carries the exit status. Any other error is an unexpected failure,
    # which has status 1.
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
    # Remove the temporary folder, also after a failure.
    if ($tmp -and (Test-Path -LiteralPath $tmp)) { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
  }
}

# Run the install. A script that runs as a file ends with the exit status. A script that runs through iex
# must not close the window of the user, so it only sets $LASTEXITCODE when the install failed and returns.
Install-Azlin
if ($PSCommandPath) {
  exit $script:AzlinCode
} elseif ($script:AzlinCode -ne 0) {
  $global:LASTEXITCODE = $script:AzlinCode
}
