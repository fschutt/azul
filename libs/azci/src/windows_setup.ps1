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
#   6. the task `azci-look`, which runs as SYSTEM when the service asks: it ends what a program of another machine left running, and counts it
# An account or a folder with one of these names that this script did not make stops it, and nothing is changed.
# -Later leaves the task standing still, for a machine that joins first; -Start then starts it and waits until it listens.
# The passwords are made here, and nobody sees them: that of `azci` goes to the task, that of `azci-job` into a file for the service.
# A second run makes new passwords and leaves the network, the keys, the jobs and the addresses of the firewall as they are. -Undo takes 1, 3, 4, 5 and 6 back, and the folder stays.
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
# what the accounts say about themselves is also how this script knows its own again
$About = @{ $Service = 'Runs the service of azci'; $Runner = 'Runs the programs of other machines for azci' }
$Task = 'azci-listener'
$Look = 'azci-look'
$RuleIn = 'azci-listener'
$RuleOut = 'azci-job no network'
$Root = Join-Path $env:ProgramData 'Azlin'
$Bin = Join-Path $Root 'bin'
$Store = Join-Path $Root 'azci'
$Seen = Join-Path $Root 'look'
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

# Whether an account is there, and is one that this script made.
function Test-Ours([string]$Name) {
  $user = Get-LocalUser -Name $Name -ErrorAction SilentlyContinue
  return ($null -ne $user -and $user.Description -ceq $About[$Name])
}

# Gives an account the right to run tasks without a login, beside the accounts that have it, or takes it back.
function Set-BatchLogon([string]$Sid, [bool]$Has) {
  $folder = Join-Path $env:TEMP ('azci-rights-' + [Guid]::NewGuid().ToString('N'))
  New-Item -ItemType Directory -Path $folder | Out-Null
  try {
    $inf = Join-Path $folder 'rights.inf'
    $db = Join-Path $folder 'rights.sdb'
    Invoke-Checked 'secedit /export' { secedit.exe /export /cfg $inf /areas USER_RIGHTS /quiet }
    $line = Get-Content $inf | Where-Object { $_ -match '^SeBatchLogonRight\s*=' } | Select-Object -First 1
    $held = @()
    if ($line) { $held = @(($line -split '=', 2)[1].Split(',') | ForEach-Object { $_.Trim() } | Where-Object { $_ }) }
    if (($held -contains "*$Sid") -eq $Has) { return }
    $all = @($held | Where-Object { $_ -ne "*$Sid" })
    if ($Has) { $all += "*$Sid" }
    $text = "[Unicode]`r`nUnicode=yes`r`n[Version]`r`nsignature=`"`$CHICAGO`$`"`r`nRevision=1`r`n[Privilege Rights]`r`nSeBatchLogonRight = $($all -join ',')`r`n"
    Set-Content -LiteralPath $inf -Value $text -Encoding Unicode
    Invoke-Checked 'secedit /configure' { secedit.exe /configure /db $db /cfg $inf /areas USER_RIGHTS /quiet }
  } finally {
    Remove-Item -LiteralPath $folder -Recurse -Force
  }
}

function Invoke-Checked([string]$What, [scriptblock]$Do) {
  & $Do | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "$What ended with $LASTEXITCODE" }
}

# Ends every process of an account and throws when one is left.
function Stop-ProcessesOf([string]$Sid) {
  for ($i = 0; $i -lt 50; $i++) {
    $left = @(Get-CimInstance Win32_Process | Where-Object { (Invoke-CimMethod -InputObject $_ -MethodName GetOwnerSid -ErrorAction SilentlyContinue).Sid -eq $Sid })
    if ($left.Count -eq 0) { return }
    $left | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 100
  }
  throw "$($left.Count) of its processes do not end"
}

if ($Undo) {
  Stop-Azci
  $failed = @()
  # each step by itself: one that fails leaves the others to be done. The network stays closed to an account whose programs still run
  $steps = [ordered]@{
    "the service $Task" = { if (Get-ScheduledTask -TaskName $Task -ErrorAction SilentlyContinue) { Unregister-ScheduledTask -TaskName $Task -Confirm:$false } }
    "the task $Look" = { if (Get-ScheduledTask -TaskName $Look -ErrorAction SilentlyContinue) { Unregister-ScheduledTask -TaskName $Look -Confirm:$false } }
    'the variables of the machine' = { foreach ($name in $Variables.Keys) { [Environment]::SetEnvironmentVariable($name, $null, 'Machine') } }
    "the account $Service" = {
      if (Test-Ours $Service) {
        Set-BatchLogon (Get-LocalUser -Name $Service).SID.Value $false
        Remove-LocalUser -Name $Service
      } elseif (Get-LocalUser -Name $Service -ErrorAction SilentlyContinue) { Write-Host "AzCI: the account $Service stays: azci did not make it" }
    }
    "the account $Runner and the filters of the network" = {
      if (Test-Ours $Runner) {
        Disable-LocalUser -Name $Runner
        Stop-ProcessesOf (Get-LocalUser -Name $Runner).SID.Value
        Remove-LocalUser -Name $Runner
      } elseif (Get-LocalUser -Name $Runner -ErrorAction SilentlyContinue) { Write-Host "AzCI: the account $Runner stays: azci did not make it" }
      Remove-AzciRules
      Invoke-Checked 'azci __exe-network' { & $Exe __exe-network as-before }
    }
  }
  foreach ($step in $steps.GetEnumerator()) {
    try { & $step.Value } catch { $failed += "$($step.Key): $($_.Exception.Message)" }
  }
  if ($failed.Count -gt 0) {
    Write-Host 'AzCI: not everything is gone:'
    $failed | ForEach-Object { Write-Host "  $_" }
    exit 7
  }
  Write-Host "AzCI: the service, its accounts and its rules are gone. $Root stays: it holds the keys and the jobs."
  exit 0
}

# A key that an administrator made here belongs to that administrator alone, and the service could not read it. Every file and folder with rights of its own gets
# the rights of the folder. Then the service starts, and it says with the file `listening` that it takes calls.
# Never through a link, and never below `jobs`: what lies there was written by programs of other machines, and a link of theirs would open another folder.
function Reset-Rights([string]$Folder) {
  foreach ($item in @(Get-ChildItem -LiteralPath $Folder -Force)) {
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
    if ($item.FullName -eq (Join-Path $Store 'jobs')) { continue }
    $acl = $null
    try { $acl = $item.GetAccessControl('Access') } catch { Write-Host "AzCI: the rights of $($item.FullName) are not known: $($_.Exception.Message)" }
    if ($null -eq $acl -or $acl.AreAccessRulesProtected -or $acl.GetAccessRules($true, $false, [Security.Principal.SecurityIdentifier]).Count -gt 0) {
      Invoke-Checked "icacls $($item.FullName)" { icacls.exe $item.FullName /reset /Q }
    }
    if ($item.PSIsContainer) { Reset-Rights $item.FullName }
  }
}

function Start-Listener {
  Get-ScheduledTask -TaskName $Task | Stop-ScheduledTask
  foreach ($folder in @($Store, $Node)) { Reset-Rights $folder }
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

# A password that nobody has to type: 32 random bytes, and the kinds of signs that a rule for passwords asks for.
function New-Password {
  $bytes = New-Object byte[] 32
  $random = [Security.Cryptography.RandomNumberGenerator]::Create()
  $random.GetBytes($bytes)
  $random.Dispose()
  return ([Convert]::ToBase64String($bytes) + 'aZ1!')
}

# Stops the set-up when an account with this name is there that this script did not make, or one that got more rights since.
function Assert-Account([string]$Name) {
  $user = Get-LocalUser -Name $Name -ErrorAction SilentlyContinue
  if ($null -eq $user) { return }
  if (-not (Test-Ours $Name)) {
    Write-Host "AzCI: this machine has an account $Name that azci did not make. Rename or remove it, and start this line again. Nothing was changed."
    exit 9
  }
  foreach ($group in @(([ADSI]"WinNT://$env:COMPUTERNAME/$Name,user").Invoke('Groups'))) {
    $called = $group.GetType().InvokeMember('Name', 'GetProperty', $null, $group, $null)
    if ((Get-LocalGroup -Name $called).SID.Value -ne 'S-1-5-32-545') {
      Write-Host "AzCI: the account $Name is in the group $called and has too many rights for azci. Take it out, and start this line again. Nothing was changed."
      exit 9
    }
  }
}

function Set-Account([string]$Name, [string]$Password) {
  $secret = ConvertTo-SecureString $Password -AsPlainText -Force
  if (Get-LocalUser -Name $Name -ErrorAction SilentlyContinue) {
    Set-LocalUser -Name $Name -Password $secret -PasswordNeverExpires $true
    Enable-LocalUser -Name $Name
  } else {
    New-LocalUser -Name $Name -Password $secret -PasswordNeverExpires -AccountNeverExpires -UserMayNotChangePassword -Description $About[$Name] | Out-Null
  }
  # by its number: the group has another name on a Windows in another language
  $users = Get-LocalGroup -SID 'S-1-5-32-545'
  Add-LocalGroupMember -Group $users -Member $Name -ErrorAction SilentlyContinue
  return (Get-LocalUser -Name $Name).SID.Value
}

# Stops the set-up when something stands there that is no plain folder, or that belongs to somebody else: its owner could always change its rights.
function Assert-Folder([string]$Folder) {
  $item = Get-Item -LiteralPath $Folder -Force -ErrorAction SilentlyContinue
  if ($null -eq $item) { return }
  $why = $null
  if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { $why = 'is no plain folder' }
  else {
    $owner = $item.GetAccessControl('Owner').GetOwner([Security.Principal.SecurityIdentifier])
    if (@('S-1-5-32-544', 'S-1-5-18') -notcontains $owner.Value) {
      $name = $owner.Value
      try { $name = $owner.Translate([Security.Principal.NTAccount]).Value } catch { $name = $owner.Value }
      $why = "belongs to $name and not to the administrators"
    }
  }
  if ($why) {
    Write-Host "AzCI: $Folder $why. Look at what it is, move it away, and start this line again."
    exit 9
  }
}

# Makes a folder that is closed from its first moment to everybody but administrators, SYSTEM and the accounts in $More, or closes one that is there.
function Set-Closed([string]$Folder, [string]$More) {
  $acl = New-Object Security.AccessControl.DirectorySecurity
  $acl.SetSecurityDescriptorSddlForm("O:BAG:BAD:P(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)$More")
  Assert-Folder $Folder
  if (-not (Test-Path -LiteralPath $Folder)) { [IO.Directory]::CreateDirectory($Folder, $acl) | Out-Null }
  # somebody can have been faster
  Assert-Folder $Folder
  $there = (Get-Item -LiteralPath $Folder -Force).GetAccessControl('Access').GetSecurityDescriptorSddlForm('Access') -replace '^D:PAI', 'D:P'
  if ($there -ne ($acl.GetSecurityDescriptorSddlForm('Access') -replace '^D:PAI', 'D:P')) { [IO.Directory]::SetAccessControl($Folder, $acl) }
}

# The task that looks for what a program left. The service may read and start it (GRGX) and not change it.
function Register-Look([string]$ServiceSid, [string]$RunnerSid) {
  $service = New-Object -ComObject Schedule.Service
  $service.Connect()
  $made = $service.NewTask(0)
  $made.RegistrationInfo.Description = 'Ends and counts what a program of another machine left running, for azci'
  $made.Settings.ExecutionTimeLimit = 'PT1M'
  $made.Settings.DisallowStartIfOnBatteries = $false
  $made.Settings.StopIfGoingOnBatteries = $false
  # one after the other, and not behind the programs that it ends
  $made.Settings.MultipleInstances = 1
  $made.Settings.Priority = 4
  $action = $made.Actions.Create(0)
  $action.Path = $program
  $action.Arguments = "__exe-look $RunnerSid"
  $action.WorkingDirectory = $Bin
  $service.GetFolder('\').RegisterTaskDefinition($Look, $made, 6, 'S-1-5-18', $null, 5, "D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;GRGX;;;$ServiceSid)") | Out-Null
}

if ($Start) { Start-Listener; exit 0 }

foreach ($name in @($Service, $Runner)) { Assert-Account $name }
foreach ($folder in @($Root, $Bin, $Store, $Node, $Seen)) { Assert-Folder $folder }

Write-Host "AzCI: the accounts $Service and $Runner"
$servicePassword = New-Password
$runnerPassword = New-Password
$serviceSid = Set-Account $Service $servicePassword
$runnerSid = Set-Account $Runner $runnerPassword
Set-BatchLogon $serviceSid $true

Write-Host "AzCI: the folder $Root"
Stop-Azci
# the outer one first: after it nobody else puts anything into it
Set-Closed $Root '(A;OICI;0x1200a9;;;BU)'
Set-Closed $Bin '(A;OICI;0x1200a9;;;BU)'
Set-Closed $Store "(A;OICI;0x1301bf;;;$serviceSid)"
Set-Closed $Node "(A;OICI;0x1301bf;;;$serviceSid)"
Set-Closed $Seen "(A;OICI;0x1200a9;;;$serviceSid)"
$program = Join-Path $Bin 'azci.exe'
$again = [IO.Path]::GetFullPath($Exe) -eq $program
# a program loads libraries from its own folder, so nothing else stays there
foreach ($item in @(Get-ChildItem -LiteralPath $Bin -Force)) {
  if ($again -and $item.FullName -eq $program) { continue }
  Remove-Item -LiteralPath $item.FullName -Recurse -Force
}
if (-not $again) { Copy-Item -LiteralPath $Exe -Destination $program }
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

Register-Look $serviceSid $runnerSid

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
