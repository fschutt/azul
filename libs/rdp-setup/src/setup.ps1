# Runs one line on this server and tells how it went. A program on another computer signed in here over remote desktop and started this script; it is
# the same for every server. What differs from server to server is data at the end of the file, one `name=value` in a line. PowerShell can keep the text
# of scripts in its log, so the line that starts this script cuts the data off, and the script reads the file once more to get at it.
#
# The way back is the file \\tsclient\azci\answer, in the memory of that other program. The script writes these lines into it:
#   AZ-RDP=started            this script runs
#   AZ-RDP=asking             Windows asks "Do you want to allow this app to make changes?" now
#   AZ-RDP=refused            the answer to that question was no
#   AZ-RDP=not-admin          this account is no administrator
#   AZ-NEW=done|refused       the account has the new password, or Windows did not take it
#   AZ-RDP=running            the line has started
#   | some text               the line printed "some text"
#   AZ-RDP=end 0              the line ended, 0 is its exit code
#   AZ-RDP=late               the line took too long and was ended
#   AZ-RDP=broken             this script itself failed; the line before says why
# At its end the script signs this session out, so that no open session stays behind.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

$Folder = '\\tsclient\azci'
$Data = @{}
# The mark is put together here: the starting line cuts the file at the first place where it stands in one piece.
foreach ($row in (([IO.File]::ReadAllText("$Folder\azci.ps1") -split ('#' + 'data'), 2)[1] -split "`n")) {
  $pair = $row -split '=', 2
  if ($pair.Count -eq 2) { $Data[$pair[0]] = $pair[1] }
}
# The values are Base64, so no sign in them means anything to PowerShell.
function Read-Value([string]$Name) { return [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($Data[$Name])) }

$Answer = $null
function Open-Answer {
  $script:Answer = New-Object IO.FileStream("$Folder\answer", [IO.FileMode]::Append, [IO.FileAccess]::Write, [IO.FileShare]::ReadWrite, 4096, [IO.FileOptions]::WriteThrough)
}
# The other computer can go away. The line then still runs to its end, and the session is still signed out.
function Write-Answer([string]$Text) {
  if ($null -eq $script:Answer) { return }
  try {
    $bytes = [Text.Encoding]::UTF8.GetBytes($Text + "`n")
    $script:Answer.Write($bytes, 0, $bytes.Length)
    $script:Answer.Flush()
  } catch { $script:Answer = $null }
}
function Close-Answer {
  if ($null -ne $script:Answer) { try { $script:Answer.Dispose() } catch { }; $script:Answer = $null }
}
function Close-Session {
  Close-Answer
  $logoff = Join-Path $env:windir 'System32\logoff.exe'
  if (Test-Path -LiteralPath $logoff) { & $logoff } else { & (Join-Path $env:windir 'System32\shutdown.exe') /l }
}

# Gives the signed-in account another password. A domain keeps the passwords of its accounts itself, so only an account of this machine is changed.
function Set-NewPassword {
  $me = [Security.Principal.WindowsIdentity]::GetCurrent()
  $secret = New-Object Security.SecureString
  $bytes = [Convert]::FromBase64String($Data['new'])
  try {
    foreach ($sign in [Text.Encoding]::UTF8.GetChars($bytes)) { $secret.AppendChar($sign) }
    Set-LocalUser -SID $me.User -Password $secret
    Write-Answer 'AZ-NEW=done'
  } catch {
    Write-Answer ('| ' + $_.Exception.GetType().Name)
    Write-Answer 'AZ-NEW=refused'
  } finally {
    [Array]::Clear($bytes, 0, $bytes.Length)
    $secret.Dispose()
  }
}

# Runs the line in a PowerShell of its own, passes on what it prints and ends it, with all it started, when the time is over.
function Invoke-Line([string]$Line, [int]$Seconds) {
  $info = New-Object Diagnostics.ProcessStartInfo
  $info.FileName = Join-Path $PSHOME 'powershell.exe'
  # 101 stays when no program of the line ran at all, for example because the download failed
  $info.EnvironmentVariables['AZ_LINE'] = '[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; $ProgressPreference = ''SilentlyContinue''; $global:LASTEXITCODE = 101; ' + $Line + '; exit $LASTEXITCODE'
  $info.Arguments = '-NoProfile -NonInteractive -Command "& ([ScriptBlock]::Create($env:AZ_LINE))"'
  $info.UseShellExecute = $false
  $info.RedirectStandardInput = $true
  $info.RedirectStandardOutput = $true
  $info.RedirectStandardError = $true
  $info.StandardOutputEncoding = New-Object Text.UTF8Encoding $false
  $info.StandardErrorEncoding = New-Object Text.UTF8Encoding $false
  $child = [Diagnostics.Process]::Start($info)
  $child.StandardInput.Close()
  Write-Answer 'AZ-RDP=running'
  $end = [DateTime]::UtcNow.AddSeconds($Seconds)
  $streams = @($child.StandardOutput, $child.StandardError)
  $waits = @($streams[0].ReadLineAsync(), $streams[1].ReadLineAsync())
  $rows = 0
  try {
    while (($null -ne $waits[0] -or $null -ne $waits[1]) -and [DateTime]::UtcNow -lt $end) {
      $open = [Threading.Tasks.Task[]]@($waits | Where-Object { $null -ne $_ })
      [Threading.Tasks.Task]::WaitAny($open, 500) | Out-Null
      foreach ($i in 0, 1) {
        if ($null -eq $waits[$i] -or -not $waits[$i].IsCompleted) { continue }
        $text = $waits[$i].Result
        if ($null -eq $text) { $waits[$i] = $null; continue }
        $rows++
        # a line that prints without end does not fill the answer
        if ($rows -le 2000) { Write-Answer ('| ' + $text.Substring(0, [Math]::Min($text.Length, 1000))) }
        $waits[$i] = $streams[$i].ReadLineAsync()
      }
    }
    # A program can close both outputs and still run, so its end has a time of its own.
    if ($null -eq $waits[0] -and $null -eq $waits[1] -and $child.WaitForExit(30000)) {
      Write-Answer ('AZ-RDP=end ' + $child.ExitCode)
    } else {
      Write-Answer 'AZ-RDP=late'
    }
  } finally {
    if (-not $child.HasExited) { & (Join-Path $env:windir 'System32\taskkill.exe') /PID $child.Id /T /F | Out-Null }
  }
}

# The line that starts this script can be typed a second time when the first PowerShell was slow. Only one of the two goes on.
$first = $false
$once = New-Object Threading.Mutex $true, 'Local\azci-rdp-setup', ([ref]$first)
if (-not $first) { exit 0 }

Open-Answer
try {
  Write-Host 'AzCI sets up this server. This window closes by itself.'
  Write-Answer 'AZ-RDP=started'
  $me = [Security.Principal.WindowsIdentity]::GetCurrent()
  # S-1-5-32-544 is the group of the administrators in every language
  $admins = New-Object Security.Principal.SecurityIdentifier 'S-1-5-32-544'
  if (-not (New-Object Security.Principal.WindowsPrincipal $me).IsInRole($admins)) {
    # An administrator who runs without the full rights has the group as "for refusals only".
    $could = @($me.Claims | Where-Object { $_.Type -like '*/denyonlysid' -and $_.Value -eq $admins.Value }).Count -gt 0
    if (-not $could) {
      Write-Answer 'AZ-RDP=not-admin'
    } else {
      Write-Answer 'AZ-RDP=asking'
      Close-Answer
      $once.Dispose()
      $again = '-NoProfile -Command "' + (Read-Value 'start') + '"'
      try {
        Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -Verb RunAs -ArgumentList $again
        # the new PowerShell does the work and signs the session out
        exit 0
      } catch {
        Open-Answer
        Write-Answer 'AZ-RDP=refused'
      }
    }
  } else {
    if ($Data.ContainsKey('new')) { Set-NewPassword }
    Invoke-Line (Read-Value 'line') ([int](Read-Value 'seconds'))
  }
} catch {
  Write-Answer ('| ' + $_.Exception.Message)
  Write-Answer 'AZ-RDP=broken'
}
Close-Session
