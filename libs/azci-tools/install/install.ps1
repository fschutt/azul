& { # PowerShell reads this block up to its last line before it runs any of it. A download of this script that breaks off has no last
# line, so PowerShell reports the missing } and the install does not begin.
#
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
# Processor levels:
# - A manifest of format 2 lists, for an x86_64 platform, one file for each processor level (x86-64-v2, x86-64-v3, x86-64-v4):
#   the last word of the file line names the level. The script asks Windows which features the processor has
#   (IsProcessorFeaturePresent), takes the best level that the processor runs, and runs the downloaded file once with --version.
#   When that run stops on an illegal instruction, the script says so in one line and takes the next lower level.
# - Windows has a call for some features only. The levels and the features that are asked are written into this script from
#   libs/azci/src/artifact.rs, where they exist once; the run of the file decides for the others.
# - A manifest of format 1, and every file line without a level (arm64), names one file for the platform.
# - Every build is run once with --version before it is installed. A build that does not start on this machine, or that does not
#   answer within a minute, is refused, and the program that was installed before stays.
#
# Time limits:
# - A server that does not answer, or sends no data, for 30 seconds is given up after two more tries. A connection that breaks is
#   tried again twice. Each try ends after an hour at the latest.
# - A download is stopped when the file grows larger than it may be.
# - azlin-verify and the first run of the program have a minute each.
#
# Changes on this machine:
# - It creates the install folder if it is missing and writes <program>.exe there. The default folder is
#   %LOCALAPPDATA%\Programs\azlin. When the manifest has a serial, it also writes the file .<program>.serial
#   in the same folder.
# - A program that runs while it is updated goes on: its file is renamed to .<program>.old-<number>, and the next install removes it.
# - It makes a temporary folder in the temp path (%TEMP% on Windows) and removes it when the script ends.
# - It runs as the current user and needs no administrator rights.
# - It does not edit the PATH, the registry or a profile. If the install folder is not on the PATH, it prints
#   a hint.
# - It adds TLS 1.2 to the protocols that the current PowerShell session allows.
# - It runs the downloaded program azlin-verify, which reads the public key, the manifest and the signature,
#   prints one line and contacts no one. It runs only after its SHA-256 matches the one in this script.
# - It runs the program to install once with --version, after its size and SHA-256 match the manifest.
# - Started with iex, it leaves the two variables AzlinStep and AzlinCode in the session.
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
# - A fresh install has no stored serial yet. The manifest therefore carries the time it was written ("issued N", seconds
#   since 1970, covered by the signature), and the script refuses a manifest issued more than 400 days ago, or one that lacks
#   an issued line. A manifest issued more than two days in the future points at a wrong clock and is refused too.
# - The id of the release key is printed at the start and again at the end of the install, so that a person can compare it
#   with the published id.
#
# Environment variables (all optional):
# - AZLIN_INSTALL_SOURCE is an https address or a folder with a full path (a file:// prefix is accepted).
#   The default is the folder of this script when it runs as a file and holds <program>\manifest, and the
#   tools host otherwise.
# - AZLIN_INSTALL_DIR is the install folder. The default is %LOCALAPPDATA%\Programs\azlin.
# - AZLIN_INSTALL_PROGRAM is the program to install. The default is the one written into this script.
# - AZLIN_INSTALL_MAX_AGE_DAYS is the number of days (1 to 99999) that a manifest may be old. The default is 400.
# - AZLIN_INSTALL_PLATFORM is <arch>-<os> and replaces the detected system. It is meant for tests.
# - AZLIN_INSTALL_CPUFEATURES is a comma-separated list of the numbers of IsProcessorFeaturePresent that the processor has, or the
#   word unknown for a system that does not tell. It replaces the call to Windows and is meant for tests.
# - PROCESSOR_ARCHITECTURE and PROCESSOR_ARCHITEW6432 name the processor. PATH and LOCALAPPDATA are only read.
#
# Exit status:
# - 0 means the program is installed. 1 means an unexpected failure.
# - 2 means this system or this copy cannot install (unsupported system, unfilled template, a processor that runs none of the files
#   of the manifest, a program that does not start here).
# - 3 means a file could not be fetched. 5 means a file could not be written into the install folder.
# - 4 means a check failed (signature, SHA-256, size, manifest, age of the manifest or serial). The install folder is unchanged.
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

__BASELINES__

# Write-AzlinNote prints a message line.
function Write-AzlinNote([string]$Text) { Write-Host $Text }
# Write-AzlinStep counts a step and prints "[n/5] text".
function Write-AzlinStep([string]$Text) { $script:AzlinStep = $script:AzlinStep + 1; Write-Host ('[{0}/{1}] {2}' -f $script:AzlinStep, $AzlinSteps, $Text) }
# Stop-AzlinInstall ends the install with an exit status and a message. It throws an error, which
# Install-Azlin catches at the end.
function Stop-AzlinInstall([int]$ExitCode, [string]$Text) { throw ('AZLIN:{0}:{1}' -f $ExitCode, $Text) }

# Get-AzlinSha256 returns the SHA-256 of a file as lowercase hex.
function Get-AzlinSha256([string]$Path) {
  $sha = [System.Security.Cryptography.SHA256]::Create()
  $stream = [System.IO.File]::OpenRead($Path)
  try { return ([System.BitConverter]::ToString($sha.ComputeHash($stream))).Replace('-', '').ToLowerInvariant() } finally { $stream.Dispose() }
}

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

# Test-AzlinFeature tells whether the processor has the feature with this number for IsProcessorFeaturePresent. Without the call
# (AZLIN_INSTALL_CPUFEATURES, for tests) the list of numbers in that variable answers; the word unknown makes it fail.
function Test-AzlinFeature([int]$Code) {
  if ($null -ne $env:AZLIN_INSTALL_CPUFEATURES) {
    if ($env:AZLIN_INSTALL_CPUFEATURES -eq 'unknown') { throw 'the system does not tell the features of the processor' }
    return ((',' + $env:AZLIN_INSTALL_CPUFEATURES + ',').Contains(',' + $Code + ','))
  }
  if (-not ('AzlinInstall.Cpu' -as [type])) {
    Add-Type -Namespace AzlinInstall -Name Cpu -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool IsProcessorFeaturePresent(uint feature);'
  }
  return [AzlinInstall.Cpu]::IsProcessorFeaturePresent([uint32]$Code)
}
# Get-AzlinMissing returns the names of the features of a baseline that the processor lacks (an empty list when it runs the
# baseline), or $null when the system does not tell.
function Get-AzlinMissing($Baseline) {
  $lacking = @()
  foreach ($probe in $Baseline.Probes) {
    try { $has = Test-AzlinFeature $probe[0] } catch { return $null }
    if (-not $has) { $lacking += $probe[1] }
  }
  return ,$lacking
}

# Save-AzlinAddress downloads one https address into the file Dest. It throws an error with the reason when the server does not
# answer or sends no data for 30 seconds, when the connection breaks, when the file is larger than Most bytes, and after an hour.
function Save-AzlinAddress([string]$Address, [string]$Dest, [long]$Most) {
  $silence = 30000
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  $request = [System.Net.WebRequest]::Create($Address)
  $request.Timeout = $silence
  $request.UserAgent = 'azlin-install'
  $response = $null
  $file = $null
  try {
    $response = $request.GetResponse()
    if ($response.ResponseUri.Scheme -ne 'https') { throw 'the server sends to an address that is not https' }
    $stream = $response.GetResponseStream()
    $file = [System.IO.File]::Create($Dest)
    $buffer = New-Object byte[] 65536
    [long]$total = 0
    while ($true) {
      $read = $stream.ReadAsync($buffer, 0, $buffer.Length)
      if (-not $read.Wait($silence)) { throw 'the server sent no data for 30 seconds' }
      if ($read.Result -eq 0) { break }
      $total += $read.Result
      if ($total -gt $Most) { throw ('the file is larger than the ' + $Most + ' bytes that it may have') }
      if ($clock.Elapsed.TotalMinutes -gt 60) { throw 'it took longer than an hour' }
      $file.Write($buffer, 0, $read.Result)
    }
    if ($response.ContentLength -ge 0 -and $total -ne $response.ContentLength) { throw 'the connection broke before the file was complete' }
  } finally {
    if ($file) { $file.Dispose() }
    # Abort ends a read that still waits for the server.
    $request.Abort()
    if ($response) { $response.Close() }
  }
}
# Get-AzlinFile copies the file Name from the source to Dest. Most is the largest size that the file may have. A file that cannot
# be fetched ends the install with status 3.
# - An https source is downloaded. It is tried three times, except when the server says that it does not have the file (a status of
#   400 to 499) and when the file is too large.
# - A folder source is copied.
function Get-AzlinFile([string]$Source, [string]$Name, [string]$Dest, [long]$Most) {
  if ($Source.StartsWith('https://')) {
    for ($attempt = 1; $true; $attempt++) {
      try {
        Save-AzlinAddress ($Source + '/' + $Name) $Dest $Most
        return
      } catch {
        $cause = $_.Exception.GetBaseException()
        $why = $cause.Message
        $final = $why.StartsWith('the file is larger') -or $why.StartsWith('it took longer')
        for ($error1 = $_.Exception; $null -ne $error1; $error1 = $error1.InnerException) {
          if ($error1 -is [System.Net.WebException]) {
            $why = $error1.Message
            if ($null -ne $error1.Response -and [int]$error1.Response.StatusCode -ge 400 -and [int]$error1.Response.StatusCode -lt 500) { $final = $true }
          }
        }
        if ($final -or $attempt -ge 3) { Stop-AzlinInstall 3 ('download failed: ' + $Source + '/' + $Name + ': ' + $why) }
        Write-AzlinNote ('azlin install: ' + $why + '; fetching ' + $Name + ' again (try ' + ($attempt + 1) + ' of 3)')
        Start-Sleep -Seconds 1
      }
    }
  } else {
    $from = Join-Path $Source $Name
    if (-not (Test-Path -LiteralPath $from -PathType Leaf)) { Stop-AzlinInstall 3 ('not in the local source: ' + $from) }
    Copy-Item -LiteralPath $from -Destination $Dest
  }
}

# Invoke-AzlinProgram runs a program without input for at most Seconds. It returns TimedOut, Code (the exit status) and Said (the
# first line of its standard error). Both outputs are read at the same time, so that a program that writes much to one of them does
# not wait for the script. A program that takes longer is stopped with the processes that it started.
function Invoke-AzlinProgram([string]$Path, [string]$Arguments, [int]$Seconds) {
  $start = New-Object System.Diagnostics.ProcessStartInfo
  $start.FileName = $Path
  $start.Arguments = $Arguments
  $start.UseShellExecute = $false
  $start.RedirectStandardInput = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  $process = [System.Diagnostics.Process]::Start($start)
  $process.StandardInput.Close()
  $output = $process.StandardOutput.ReadToEndAsync()
  $errors = $process.StandardError.ReadToEndAsync()
  if (-not $process.WaitForExit($Seconds * 1000)) {
    # Kill($true) stops the whole tree and exists in PowerShell 7. Windows PowerShell 5.1 has taskkill for it.
    try { $process.Kill($true) } catch {
      $ErrorActionPreference = 'Continue'
      try { & taskkill.exe /T /F /PID $process.Id 2>&1 | Out-Null } catch { }
      try { $process.Kill() } catch { }
    }
    return @{ TimedOut = $true; Code = -1; Said = '' }
  }
  # The text is complete when every process that got the output has ended. Five seconds are enough for the program itself.
  [void]$output.Wait(5000)
  $said = ''
  if ($errors.Wait(5000)) { $said = (($errors.Result -split "`n")[0]).Trim() }
  return @{ TimedOut = $false; Code = $process.ExitCode; Said = $said }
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
    # The address of C:\tools is file:///C:/tools, with a third slash before the drive.
    if ($source.StartsWith('file://')) { $source = $source.Substring(7) }
    if ($source -match '^/[A-Za-z]:') { $source = $source.Substring(1) }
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
    Get-AzlinFile $source ($AzlinProgram + '/manifest') $manifestPath 1048576
    Get-AzlinFile $source ($AzlinProgram + '/manifest.sig') $sigPath 1048576
    Get-AzlinFile $source ('azlin-verify-' + $platform + $exe) $verifyPath 67108864

    # step 3: the check tool must match the SHA-256 in this script before it runs. This protects against a
    # replaced check tool, which could report any signature as valid.
    Write-AzlinStep 'checking the check tool and the signature of the manifest'
    $got = Get-AzlinSha256 $verifyPath
    if ($got -ne $verifySha) { Stop-AzlinInstall 4 ('azlin-verify-' + $platform + $exe + ' has the sha256 ' + $got + ', this script expects ' + $verifySha) }
    if ($unixHost) { & chmod 755 $verifyPath }
    # Run the check tool with the public key, the manifest and the signature, and read its output.
    # - A tool that cannot start ends the install with status 2.
    # - A non-zero exit status of the tool means the signature did not verify, and the manifest is not read.
    $verifyArguments = $AzlinPublicKey + ' "' + $manifestPath + '" "' + $sigPath + '"'
    try { $verify = Invoke-AzlinProgram $verifyPath $verifyArguments 60 } catch { Stop-AzlinInstall 2 ('cannot run the check tool: ' + $_.Exception.GetBaseException().Message) }
    if ($verify.TimedOut) { Stop-AzlinInstall 2 'the check tool azlin-verify gave no answer within a minute' }
    if ($verify.Code -ne 0) { Stop-AzlinInstall 4 ('the signature of the manifest is not good: ' + $verify.Said) }

    # The signature verified, so the manifest can be read. Each field is checked before it is used.
    # The first line must name the manifest format: 1 (one file for each platform) or 2 (the file lines of an x86_64 platform name a
    # processor level as their last word).
    $lines = [System.IO.File]::ReadAllLines($manifestPath)
    $format = 0
    if ($lines.Count -ge 1) {
      if ($lines[0].TrimEnd() -ceq 'azlin-install-manifest 1') { $format = 1 } elseif ($lines[0].TrimEnd() -ceq 'azlin-install-manifest 2') { $format = 2 }
    }
    if ($format -eq 0) { Stop-AzlinInstall 4 'the manifest has an unknown format' }
    # Read the first program, version, serial and next lines, and the file lines of this platform.
    $manifestProgram = $null; $version = $null; $next = $null; $entries = @(); $manifestSerial = $null; $manifestIssued = $null
    foreach ($line in $lines) {
      $words = $line.TrimEnd() -split ' '
      if ($words[0] -eq 'program' -and $null -eq $manifestProgram) { $manifestProgram = $words[1] }
      elseif ($words[0] -eq 'version' -and $null -eq $version) { $version = $words[1] }
      elseif ($words[0] -eq 'serial' -and $null -eq $manifestSerial) { if ($words.Count -eq 2) { $manifestSerial = $words[1] } else { $manifestSerial = 'bad' } }
      elseif ($words[0] -eq 'issued' -and $null -eq $manifestIssued) { if ($words.Count -eq 2) { $manifestIssued = $words[1] } else { $manifestIssued = 'bad' } }
      elseif ($words[0] -eq 'next' -and $null -eq $next) { $next = $line.TrimEnd().Substring(4).TrimStart() }
      elseif ($words[0] -eq 'file' -and $words.Count -ge 2 -and $words[1] -eq $platform) { $entries += ,$words }
    }
    # The manifest must be for this program, so a signed manifest of another program is rejected.
    if ($manifestProgram -ne $AzlinProgram) { Stop-AzlinInstall 4 ("the manifest is for '" + $manifestProgram + "', not for '" + $AzlinProgram + "'") }
    # The version is printed, so it may hold only letters, digits and the characters . _ + -
    if (-not $version -or $version -notmatch '^[0-9A-Za-z._+-]+$') { Stop-AzlinInstall 4 'the manifest has no usable version' }
    # The next command is printed at the end. It must be printable text, with no terminal control codes.
    if (-not $next) { $next = $AzlinProgram + ' --help' }
    if ($next -notmatch '^[\x20-\x7E]+$') { Stop-AzlinInstall 4 'the next command in the manifest has characters that are not text' }
    # The manifest carries the time it was written, a line "issued N" (seconds since 1970). The signature covers it, so a fresh
    # install takes a recent signed manifest only: a manifest is refused when it is older than the limit, when it lacks an
    # issued line, and when it is issued more than two days after the clock of this machine.
    $maxAge = '400'
    if ($env:AZLIN_INSTALL_MAX_AGE_DAYS) { $maxAge = $env:AZLIN_INSTALL_MAX_AGE_DAYS }
    if ($maxAge -cnotmatch '^[0-9]{1,5}\z' -or [int]$maxAge -lt 1) { Stop-AzlinInstall 2 ('AZLIN_INSTALL_MAX_AGE_DAYS is 1 to 99999 days, and it is ' + "'" + $maxAge + "'") }
    if ($null -eq $manifestIssued) { Stop-AzlinInstall 4 'the manifest has no issued time, so its age is unknown: fetch the current manifest from the publisher' }
    if ($manifestIssued -cnotmatch '^[0-9]{1,12}\z') { Stop-AzlinInstall 4 'the manifest has an issued time that is not digits (1 to 12)' }
    $nowSeconds = [int64][Math]::Floor(([DateTime]::UtcNow - (New-Object DateTime 1970, 1, 1)).TotalSeconds)
    $issuedSeconds = [int64]$manifestIssued
    if ($issuedSeconds -gt ($nowSeconds + 172800)) { Stop-AzlinInstall 4 'the manifest is issued in the future: check the date and time of this machine' }
    $ageDays = [int64][Math]::Floor(($nowSeconds - $issuedSeconds) / 86400)
    if ($ageDays -gt [int]$maxAge) { Stop-AzlinInstall 4 ('the manifest was issued ' + $ageDays + ' days ago, over the limit of ' + $maxAge + ' days: fetch the current manifest, or set AZLIN_INSTALL_MAX_AGE_DAYS to a higher number') }
    # A manifest without a file line for this platform has no build for it.
    if ($entries.Count -eq 0) { Stop-AzlinInstall 2 ('there is no build of ' + $AzlinProgram + ' for ' + $platform + ' yet') }
    # Each file line is "file <platform> <name> <sha256> <size> [<level>]". The name has no slash and no leading dot, so it cannot
    # refer to another path; the SHA-256 is 64 lowercase hex digits; the size is digits; the level is a short name. $builds holds
    # (name, sha256, size, level) for each file line, with the level - for a build that has none.
    $builds = @()
    $levelCount = 0
    foreach ($words in $entries) {
      if ($words.Count -ne 5 -and $words.Count -ne 6) { Stop-AzlinInstall 4 ('the manifest has a file line for ' + $platform + ' with ' + ($words.Count - 1) + ' words after file') }
      $buildLevel = '-'
      if ($words.Count -eq 6) { $buildLevel = $words[5]; $levelCount = $levelCount + 1 }
      if ($words[2] -notmatch '^[^/\\.][^/\\]*$') { Stop-AzlinInstall 4 ('the manifest names a file that is not a plain name: ' + $words[2]) }
      if ($words[3] -cnotmatch '^[0-9a-f]{64}$') { Stop-AzlinInstall 4 'the manifest has a sha256 that is not 64 hex digits' }
      if ($words[4] -notmatch '^[0-9]{1,12}$') { Stop-AzlinInstall 4 'the manifest has a size that is not a number (1 to 12 digits)' }
      if ($buildLevel -ne '-' -and $buildLevel -cnotmatch '^[a-z0-9-]{1,20}$') { Stop-AzlinInstall 4 ('the manifest names a processor level that is not a name: ' + $buildLevel) }
      $builds += ,@($words[2], $words[3], $words[4], $buildLevel)
    }
    # A level is allowed in a manifest of format 2 only. The file lines of one platform all have one or none, and those of an x86_64
    # platform have one in a manifest of format 2.
    if ($levelCount -gt 0 -and $format -ne 2) { Stop-AzlinInstall 4 'the manifest has a processor level in a file line, but its format is 1' }
    if ($levelCount -gt 0 -and $levelCount -ne $builds.Count) { Stop-AzlinInstall 4 ('the manifest has file lines for ' + $platform + ' with and without a processor level') }
    if ($platform.StartsWith('x86_64-') -and $format -eq 2 -and $levelCount -eq 0) { Stop-AzlinInstall 4 ('the manifest has a file line for ' + $platform + ' without a processor level') }

    # Choose the builds to try, the best first. Without levels it is the first build. With levels, only an x86_64 platform has a
    # table here: the builds of the levels that the processor runs, the best level first. A processor that does not tell its
    # features gets the lowest level of the manifest, and the run of the file decides.
    $try = @(,$builds[0])
    if ($levelCount -gt 0) {
      if (-not $platform.StartsWith('x86_64-')) { Stop-AzlinInstall 4 ('the manifest has processor levels for ' + $platform + ', which this script cannot pick from') }
      $try = @()
      $offered = $null
      $offeredBuild = $null
      $told = $true
      foreach ($baseline in $AzlinBaselines) {
        $found = $null
        foreach ($build in $builds) { if ($build[3] -ceq $baseline.Name) { $found = $build; break } }
        if ($null -eq $found) { continue }
        $offered = $baseline
        $offeredBuild = $found
        $lacks = Get-AzlinMissing $baseline
        if ($null -eq $lacks) { $told = $false } elseif ($lacks.Count -eq 0) { $try += ,$found }
      }
      if ($null -eq $offered) { Stop-AzlinInstall 4 'the manifest names no processor level that this script knows' }
      if (-not $told) {
        Write-AzlinNote ('azlin install: this system does not tell the features of the processor, so ' + $offered.Name + ' is tried first')
        $try = @(,$offeredBuild)
      } elseif ($try.Count -eq 0) {
        Stop-AzlinInstall 2 ('this processor runs no build of ' + $AzlinProgram + ': the lowest is ' + $offered.Name + ', and the processor lacks ' + ((Get-AzlinMissing $offered) -join ' '))
      }
    }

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
    # fails here, before anything is installed. The build is then run once with --version. When it stops on an illegal instruction
    # (the status 0xC000001D on Windows, 132 on Unix), the next build of $try is taken, the next lower level.
    if ($try[0][3] -eq '-') { Write-AzlinStep ('fetching ' + $AzlinProgram + ' ' + $version + ' for ' + $platform + ' and checking its sha256') }
    else { Write-AzlinStep ('fetching ' + $AzlinProgram + ' ' + $version + ' for ' + $platform + ' (' + $try[0][3] + ') and checking its sha256') }
    $programPath = Join-Path $tmp ('program' + $exe)
    $failed = $null
    $chosen = $false
    foreach ($build in $try) {
      $file = $build[0]; $wantSha = $build[1]; $wantSize = $build[2]; $level = $build[3]
      if ($null -ne $failed) { Write-AzlinNote ('azlin install: ' + $AzlinProgram + ' for ' + $failed + ' stopped on an illegal instruction; taking ' + $level) }
      Get-AzlinFile $source ($AzlinProgram + '/' + $file) $programPath ([long]$wantSize)
      $gotSize = (Get-Item -LiteralPath $programPath).Length
      if ([string]$gotSize -ne $wantSize) { Stop-AzlinInstall 4 ($file + ' has ' + $gotSize + ' bytes, the manifest says ' + $wantSize) }
      $got = Get-AzlinSha256 $programPath
      if ($got -ne $wantSha) { Stop-AzlinInstall 4 ($file + ' has the sha256 ' + $got + ', the manifest says ' + $wantSha) }
      if ($unixHost) { & chmod 755 $programPath }
      $name = if ($level -eq '-') { $platform } else { $level }
      try { $run = Invoke-AzlinProgram $programPath '--version' 60 } catch { Stop-AzlinInstall 2 ('cannot run ' + $AzlinProgram + ' for ' + $name + ': ' + $_.Exception.GetBaseException().Message) }
      if ($run.TimedOut) { Stop-AzlinInstall 2 ($AzlinProgram + ' for ' + $name + ' gave no answer to --version within a minute, so it was not installed') }
      if ($run.Code -eq 0) { $chosen = $true; break }
      if ($run.Code -eq -1073741795 -or $run.Code -eq 132) { $failed = $name; continue }
      Stop-AzlinInstall 2 ($AzlinProgram + ' for ' + $name + ' stops with exit ' + $run.Code + ' when it runs here: ' + $run.Said)
    }
    if (-not $chosen) { Stop-AzlinInstall 2 ('this processor runs no build of ' + $AzlinProgram + ': ' + $failed + ' stopped on an illegal instruction') }

    # step 5: put the program in place. It is copied under a .new name in the install folder and then
    # renamed, so the final name never holds a half-written program. Windows does not overwrite the file of a program that runs,
    # but it renames it. The installed file is therefore moved aside first, and moved back when the new one cannot take its place.
    Write-AzlinStep ('installing into ' + $destDir)
    try {
      New-Item -ItemType Directory -Path $destDir -Force | Out-Null
      $staged = Join-Path $destDir ('.' + $AzlinProgram + '.new')
      Copy-Item -LiteralPath $programPath -Destination $staged -Force
      if ($unixHost) { & chmod 755 $staged }
      $final = Join-Path $destDir ($AzlinProgram + $exe)
      # The files that earlier installs moved aside. One that still runs cannot be removed and stays until the next install.
      Get-ChildItem -LiteralPath $destDir -Force -Filter ('.' + $AzlinProgram + '.old-*') | Remove-Item -Force -ErrorAction SilentlyContinue
      if ($onWindows -and (Test-Path -LiteralPath $final -PathType Leaf)) {
        $aside = Join-Path $destDir ('.' + $AzlinProgram + '.old-' + [Guid]::NewGuid().ToString('N'))
        Move-Item -LiteralPath $final -Destination $aside
        try { Move-Item -LiteralPath $staged -Destination $final } catch {
          Move-Item -LiteralPath $aside -Destination $final
          throw
        }
        Remove-Item -LiteralPath $aside -Force -ErrorAction SilentlyContinue
      } else {
        Move-Item -LiteralPath $staged -Destination $final -Force
      }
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
    if ($AzlinTestKeyNote) { Write-AzlinNote ('azlin install: ' + $AzlinTestKeyNote + ' (key id ' + $AzlinKeyId + ')') } else { Write-AzlinNote ('azlin install: signed with release key id ' + $AzlinKeyId + ': compare it with the published id') }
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
}
