# Makes this Windows machine a server of an azci network. `azci native server` starts it, in a PowerShell that was started as administrator.
#
# What it changes, each step said before it is made:
#   1. two local accounts without rights: `azci` runs the service, `azci-job` runs the programs of other machines
#   2. the folder %ProgramData%\Azlin with the program and the folders of the service, open to administrators, SYSTEM and `azci` only (the program: readable)
#   3. the variables AZCI_HOME, AZCI_NODE_HOME, AZ_KEYRING and AZCI_SERVICE of the machine, so that azci typed by an administrator speaks of this service
#      and makes no second one
#   4. two rules of the firewall: UDP on the port of azci in, from the local network and the addresses in -From; nothing out for `azci-job`.
#      And four filters below the firewall, which close this machine itself to `azci-job` too
#   5. the task `azci-listener`, which starts with the machine, without a login, and again after a crash. What it says is in azci\service.log
# -Later leaves the task standing still, for a machine that joins first; -Start then starts it and waits until it listens.
# The passwords are made here, and nobody sees them: that of `azci` goes to the task, that of `azci-job` into a file for the service.
# A second run makes new passwords and leaves the network, the keys, the jobs and the addresses of the firewall as they are. -Undo takes 1, 3, 4 and 5 back, and the folder stays.
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [int]$Port = 0,
  [string[]]$From = @(),
  [switch]$Later,
  [switch]$Start,
  [switch]$Undo
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

$Service = 'azci'
$Runner = 'azci-job'
$Task = 'azci-listener'
$RuleIn = 'azci-listener'
$RuleOut = 'azci-job no network'
$Root = Join-Path $env:ProgramData 'Azlin'
$Bin = Join-Path $Root 'bin'
$Store = Join-Path $Root 'azci'
$Node = Join-Path $Root 'node'
$Variables = @{ AZCI_HOME = $Store; AZCI_NODE_HOME = $Node; AZ_KEYRING = 'file'; AZCI_SERVICE = 'off' }

$me = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
  Write-Host 'AzCI: start PowerShell as administrator, and then this line again.'
  exit 5
}

$Log = Join-Path $Store 'service.log'

# The end of the task is not the end of what it started. Only the program in the folder of the service is meant, never another azci of this machine.
function Stop-Azci {
  if (Get-ScheduledTask -TaskName $Task -ErrorAction SilentlyContinue) { Stop-ScheduledTask -TaskName $Task }
  $installed = Join-Path $Bin 'azci.exe'
  # the azci that runs this script can be that program too
  $mine = (Get-CimInstance Win32_Process -Filter "ProcessId = $PID").ParentProcessId
  for ($i = 0; $i -lt 100; $i++) {
    $left = @(Get-Process -Name azci -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $installed -and $_.Id -ne $mine })
    if ($left.Count -eq 0) { return }
    $left | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 100
  }
  Write-Host 'AzCI: the running service does not end. Restart the machine and start this line again.'
  exit 8
}

function Remove-AzciRules { Get-NetFirewallRule -DisplayName $RuleIn, $RuleOut -ErrorAction SilentlyContinue | Remove-NetFirewallRule }

if ($Undo) {
  Stop-Azci
  Unregister-ScheduledTask -TaskName $Task -Confirm:$false -ErrorAction SilentlyContinue
  Remove-AzciRules
  & $Exe __exe-network as-before
  if ($LASTEXITCODE -ne 0) { exit 7 }
  foreach ($name in $Variables.Keys) { [Environment]::SetEnvironmentVariable($name, $null, 'Machine') }
  foreach ($name in @($Service, $Runner)) { if (Get-LocalUser -Name $name -ErrorAction SilentlyContinue) { Remove-LocalUser -Name $name } }
  Write-Host "AzCI: the service, its accounts and its rules are gone. $Root stays: it holds the keys and the jobs."
  exit 0
}

# A key that an administrator made here belongs to that administrator alone, and the service could not read it. Everything below the two closed folders gets
# the rights of the folder. Then the service starts, and it says with the file `listening` that it takes calls.
function Start-Listener {
  Get-ScheduledTask -TaskName $Task | Stop-ScheduledTask
  foreach ($folder in @($Store, $Node)) {
    # through cmd: PowerShell 5.1 takes a line on standard error for the end of the script, and a folder that only the service opens gives one
    cmd.exe /d /c "icacls ""$folder\*"" /reset /T /C /Q >nul 2>nul"
  }
  $sign = Join-Path $Node 'listening'
  if (Test-Path -LiteralPath $sign) { Remove-Item -LiteralPath $sign -Force }
  Start-ScheduledTask -TaskName $Task
  if (-not (Test-Path -LiteralPath (Join-Path $Node 'network.json'))) { return }
  for ($i = 0; $i -lt 60; $i++) {
    if (Test-Path -LiteralPath $sign) { return }
    Start-Sleep -Milliseconds 500
  }
  Write-Host 'AzCI: the service does not listen after 30 seconds. It said:'
  Get-Content -LiteralPath $Log -Tail 10 -ErrorAction SilentlyContinue | Write-Host
  exit 6
}

function Invoke-Checked([string]$What, [scriptblock]$Do) {
  & $Do | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "$What ended with $LASTEXITCODE" }
}

# A password that nobody has to type: 32 random bytes, and the kinds of signs that a rule for passwords asks for.
function New-Password {
  $bytes = New-Object byte[] 32
  $random = [Security.Cryptography.RandomNumberGenerator]::Create()
  $random.GetBytes($bytes)
  $random.Dispose()
  return ([Convert]::ToBase64String($bytes) + 'aZ1!')
}

function Set-Account([string]$Name, [string]$Password, [string]$About) {
  $secret = ConvertTo-SecureString $Password -AsPlainText -Force
  if (Get-LocalUser -Name $Name -ErrorAction SilentlyContinue) {
    Set-LocalUser -Name $Name -Password $secret -PasswordNeverExpires $true
    Enable-LocalUser -Name $Name
  } else {
    New-LocalUser -Name $Name -Password $secret -PasswordNeverExpires -AccountNeverExpires -UserMayNotChangePassword -Description $About | Out-Null
  }
  # by its number: the group has another name on a Windows in another language
  $users = Get-LocalGroup -SID 'S-1-5-32-545'
  Add-LocalGroupMember -Group $users -Member $Name -ErrorAction SilentlyContinue
  return (Get-LocalUser -Name $Name).SID.Value
}

# Gives an account the right to run tasks without a login, beside the accounts that have it.
function Grant-BatchLogon([string]$Sid) {
  $folder = Join-Path $env:TEMP ('azci-rights-' + [Guid]::NewGuid().ToString('N'))
  New-Item -ItemType Directory -Path $folder | Out-Null
  try {
    $inf = Join-Path $folder 'rights.inf'
    $db = Join-Path $folder 'rights.sdb'
    Invoke-Checked 'secedit /export' { secedit.exe /export /cfg $inf /areas USER_RIGHTS /quiet }
    $line = Get-Content $inf | Where-Object { $_ -match '^SeBatchLogonRight\s*=' } | Select-Object -First 1
    $held = @()
    if ($line) { $held = @(($line -split '=', 2)[1].Split(',') | ForEach-Object { $_.Trim() } | Where-Object { $_ }) }
    if ($held -contains "*$Sid") { return }
    $all = (@($held) + "*$Sid") -join ','
    $text = "[Unicode]`r`nUnicode=yes`r`n[Version]`r`nsignature=`"`$CHICAGO`$`"`r`nRevision=1`r`n[Privilege Rights]`r`nSeBatchLogonRight = $all`r`n"
    Set-Content -LiteralPath $inf -Value $text -Encoding Unicode
    Invoke-Checked 'secedit /configure' { secedit.exe /configure /db $db /cfg $inf /areas USER_RIGHTS /quiet }
  } finally {
    Remove-Item -LiteralPath $folder -Recurse -Force
  }
}

# Closes a folder to everybody but administrators, SYSTEM and the accounts that are named with their rights.
function Set-Closed([string]$Folder, [string[]]$More) {
  New-Item -ItemType Directory -Path $Folder -Force | Out-Null
  $grants = @('*S-1-5-32-544:(OI)(CI)F', '*S-1-5-18:(OI)(CI)F') + $More
  Invoke-Checked "icacls $Folder" { icacls.exe $Folder /inheritance:r /grant:r $grants /Q }
}

if ($Start) { Start-Listener; exit 0 }

Write-Host "AzCI: the accounts $Service and $Runner"
$servicePassword = New-Password
$runnerPassword = New-Password
$serviceSid = Set-Account $Service $servicePassword 'Runs the service of azci'
$runnerSid = Set-Account $Runner $runnerPassword 'Runs the programs of other machines for azci'
Grant-BatchLogon $serviceSid

Write-Host "AzCI: the folder $Root"
Stop-Azci
Set-Closed $Bin @('*S-1-5-32-545:(OI)(CI)RX')
Set-Closed $Store @("*${serviceSid}:(OI)(CI)M")
Set-Closed $Node @("*${serviceSid}:(OI)(CI)M")
$program = Join-Path $Bin 'azci.exe'
if ([IO.Path]::GetFullPath($Exe) -ne $program) { Copy-Item -LiteralPath $Exe -Destination $program -Force }
# azci sees by this file that the folder is closed already, and does not close each new folder below to the account that made it
foreach ($folder in @($Store, $Node)) { [IO.File]::WriteAllText((Join-Path $folder '.closed'), '') }
[IO.File]::WriteAllText((Join-Path $Store 'exe-account'), "$Runner`n$runnerPassword`n")

foreach ($name in $Variables.Keys) {
  [Environment]::SetEnvironmentVariable($name, $Variables[$name], 'Machine')
}

# without an address or a port, those of the rule that is there
$rule = Get-NetFirewallRule -DisplayName $RuleIn -ErrorAction SilentlyContinue | Select-Object -First 1
if ($rule -and $From.Count -eq 0) { $From = @(($rule | Get-NetFirewallAddressFilter).RemoteAddress | Where-Object { $_ -ne 'LocalSubnet' }) }
if ($rule -and $Port -eq 0) { $Port = [int]($rule | Get-NetFirewallPortFilter).LocalPort }
if ($Port -eq 0) { $Port = 7477 }
Write-Host "AzCI: the firewall, UDP port $Port"
Remove-AzciRules
New-NetFirewallRule -DisplayName $RuleIn -Direction Inbound -Action Allow -Protocol UDP -LocalPort $Port -Program $program -RemoteAddress (@('LocalSubnet') + $From) | Out-Null
New-NetFirewallRule -DisplayName $RuleOut -Direction Outbound -Action Block -LocalUser "D:(A;;CC;;;$runnerSid)" | Out-Null
# the firewall does not look at connections of the machine to itself: this does
& $program __exe-network off $runnerSid
if ($LASTEXITCODE -ne 0) { exit 7 }

Write-Host "AzCI: the service $Task, which starts with the machine"
$sets = ($Variables.Keys | ForEach-Object { 'set "{0}={1}"' -f $_, $Variables[$_] }) -join '&& '
$action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\cmd.exe" -Argument ('/d /c {0}&& "{1}" __serve > "{2}" 2>&1' -f $sets, $program, $Log) -WorkingDirectory $Store
$trigger = New-ScheduledTaskTrigger -AtStartup
# no end after three days, which is what a task has otherwise, and again a minute after a crash
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 999 -RestartInterval ([TimeSpan]::FromMinutes(1)) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew
Register-ScheduledTask -TaskName $Task -Action $action -Trigger $trigger -Settings $settings -User $Service -Password $servicePassword -RunLevel Limited -Force | Out-Null
$servicePassword = $null
$runnerPassword = $null
if (-not $Later) { Start-Listener }
exit 0
