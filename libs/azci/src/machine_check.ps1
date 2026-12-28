# What azci asks a Windows machine about itself. It only reads. What it cannot read it leaves out: a line that is missing means
# "not known". `azci check --machine` runs it, and `machine_check.rs` reads the lines. It is read by PowerShell 5.1.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
function Say([string]$Name, $Value) {
  $text = ([string]$Value) -replace '[\x00-\x1f]', ' '
  if ($text.Length -gt 300) { $text = $text.Substring(0, 300) }
  [Console]::Out.WriteLine("AZ-$Name=$text")
}
# a question that fails leaves its lines out, and the others go on
function Ask([scriptblock]$Question) { try { & $Question } catch { [Console]::Error.WriteLine("azci check: $($_.Exception.Message)") } }

# the folder of the service: AZCI_HOME of the machine, or the usual one when there is no service yet
$store = [Environment]::GetEnvironmentVariable('AZCI_HOME', 'Machine')
if (-not $store) { $store = Join-Path $env:ProgramData 'Azlin\azci' }

Say 'system' 'windows'
Ask {
  $os = Get-CimInstance Win32_OperatingSystem
  Say 'name' $os.Caption
  Say 'build' $os.BuildNumber
  Say 'memory-kb' $os.TotalVisibleMemorySize
  Say 'memory-free-kb' $os.FreePhysicalMemory
}
Ask {
  $processors = @(Get-CimInstance Win32_Processor)
  Say 'cores' (($processors | Measure-Object NumberOfLogicalProcessors -Sum).Sum)
  $kind = switch ([int]$processors[0].Architecture) { 9 { 'x86_64' } 12 { 'aarch64' } 0 { 'i686' } default { 'other' } }
  Say 'processor' $kind
}
Ask { Say 'disk-free-kb' ([math]::Floor((Get-PSDrive ($env:SystemDrive.TrimEnd(':'))).Free / 1024)) }
$isAdministrator = (New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Say 'rights' $(if ($isAdministrator) { 'administrator' } else { 'user' })

# The way this person came in, and the ways that somebody else uses at this moment
Ask {
  if ($env:SSH_CONNECTION) { Say 'came' 'ssh' }
  elseif ($env:SESSIONNAME -like 'RDP-*') { Say 'came' 'rdp' }
  elseif (Get-Process -Name wsmprovhost -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq (Get-Process -Id $PID).SessionId }) { Say 'came' 'winrm' }
  elseif ($env:SESSIONNAME -eq 'Console') { Say 'came' 'console' }
}
# the listening session is `rdp-tcp`; one with a number is a person
Ask { Say 'rdp-in-use' $(if (@(qwinsta.exe 2>$null) -match 'rdp-tcp#\d') { 'yes' } else { 'no' }) }
Ask { Say 'winrm-in-use' $(if (Get-Process -Name wsmprovhost -ErrorAction SilentlyContinue) { 'yes' } else { 'no' }) }

$profiles = @()
Ask { $script:profiles = @(Get-NetConnectionProfile | ForEach-Object { if ($_.NetworkCategory -eq 'DomainAuthenticated') { 'Domain' } else { [string]$_.NetworkCategory } } | Sort-Object -Unique); Say 'profiles' ($script:profiles -join ',') }

# open: the firewall lets everybody in on this port, with the profile that is active; some: named addresses only; closed: no address
function Get-Door([int]$Port) {
  if ($profiles.Count -eq 0) { throw 'the active network profile is not known' }
  foreach ($name in $profiles) {
    $set = Get-NetFirewallProfile -Name $name -PolicyStore ActiveStore
    if ([string]$set.Enabled -ne 'True' -or [string]$set.DefaultInboundAction -eq 'Allow') { return 'open' }
  }
  $door = 'closed'
  $rules = @(Get-NetFirewallPortFilter -PolicyStore ActiveStore -Protocol TCP | Where-Object { @($_.LocalPort) -contains [string]$Port } | Get-NetFirewallRule)
  foreach ($rule in $rules) {
    if ([string]$rule.Enabled -ne 'True' -or [string]$rule.Direction -ne 'Inbound' -or [string]$rule.Action -ne 'Allow') { continue }
    $of = [string]$rule.Profile
    if ($of -ne 'Any' -and -not ($profiles | Where-Object { $of -match $_ })) { continue }
    $from = @(($rule | Get-NetFirewallAddressFilter).RemoteAddress)
    if ($from -contains 'Any') { return 'open' }
    $door = 'some'
  }
  return $door
}
function Test-Listens([int]$Port) { [bool](Get-NetTCPConnection -State Listen -LocalPort $Port -ErrorAction SilentlyContinue) }
Ask {
  $port = [int](Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server\WinStations\RDP-Tcp').PortNumber
  Say 'rdp' $(if (Test-Listens $port) { Get-Door $port } else { 'off' })
}
Ask {
  $doors = @(5985, 5986 | Where-Object { Test-Listens $_ } | ForEach-Object { Get-Door $_ })
  Say 'winrm' $(if ($doors.Count -eq 0) { 'off' } elseif ($doors -contains 'open') { 'open' } elseif ($doors -contains 'some') { 'some' } else { 'closed' })
}
Ask {
  $service = Get-Service sshd -ErrorAction SilentlyContinue
  if (-not $service) { Say 'ssh' 'missing'; return }
  if ([string]$service.Status -ne 'Running') { Say 'ssh' 'off'; return }
  Say 'ssh' (Get-Door 22)
}
# the ways in that the ssh server takes, by its own word. Asking it from here as a stranger does not work: ssh.exe never ends in the session of a service
Ask {
  $sshd = Get-CimInstance Win32_Service -Filter "Name='sshd'"
  if (-not $sshd -or -not $isAdministrator) { return }
  $program = $sshd.PathName.Trim('"')
  if (-not (Test-Path -LiteralPath $program)) { return }
  $ErrorActionPreference = 'Continue'
  $set = @(& $program -T 2>$null)
  if ($LASTEXITCODE -ne 0) { return }
  $ways = @(@{ publickey = 'pubkeyauthentication'; password = 'passwordauthentication'; 'keyboard-interactive' = 'kbdinteractiveauthentication' }.GetEnumerator() | Where-Object { $set -contains "$($_.Value) yes" } | ForEach-Object { $_.Key } | Sort-Object)
  Say 'ssh-ways' $(if ($ways.Count -eq 0) { 'none' } else { $ways -join ',' })
}
# the key of an administrator counts only in a file that administrators and the system alone may write
Ask {
  $file = Join-Path $env:ProgramData 'ssh\administrators_authorized_keys'
  if (-not (Test-Path -LiteralPath $file)) { Say 'ssh-key-file' 'missing'; return }
  $may = @('S-1-5-18', 'S-1-5-32-544')
  $others = @((Get-Acl -LiteralPath $file).Access | Where-Object { $may -notcontains $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value })
  Say 'ssh-key-file' $(if ($others.Count -eq 0) { 'good' } else { 'loose' })
}
Ask {
  $state = Get-MpComputerStatus
  $set = Get-MpPreference
  Say 'defender' $(if ($state.RealTimeProtectionEnabled) { 'on' } else { 'off' })
  Say 'defender-folders' $(if ([int]$set.EnableControlledFolderAccess -eq 1) { 'on' } else { 'off' })
  $jobs = Join-Path $store 'jobs'
  $stopped = @(Get-MpThreatDetection -ErrorAction SilentlyContinue | Where-Object { (@($_.Resources) -join '|').IndexOf((Split-Path -Parent $store), [StringComparison]::OrdinalIgnoreCase) -ge 0 })
  Say 'defender-stopped' $stopped.Count
  Say 'jobs-folder' $jobs
  # Windows shows the exceptions to administrators only
  if (-not $isAdministrator) { return }
  # who decides about exceptions: a rule of the company that ignores those made here, or a list that comes from there, or the tamper protection for exceptions
  $rules = @(
    @('Policies\Microsoft\Windows Defender', 'DisableLocalAdminMerge'), @('Policies\Microsoft\Windows Defender\Exclusions', 'Exclusions_Paths'),
    @('Microsoft\Windows Defender\Policy Manager', 'DisableLocalAdminMerge'), @('Microsoft\Windows Defender\Features', 'TPExclusions'))
  $company = @($rules | Where-Object { $there = Get-ItemProperty -LiteralPath "HKLM:\SOFTWARE\$($_[0])" -ErrorAction SilentlyContinue; $there -and $there.PSObject.Properties[$_[1]] -and [int]$there.($_[1]) -eq 1 })
  $list = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows Defender\Policy Manager' -ErrorAction SilentlyContinue
  if ($list -and $list.PSObject.Properties['ExcludedPaths'] -and $list.ExcludedPaths) { $company += 'ExcludedPaths' }
  Say 'defender-set-by' $(if ($company.Count -gt 0) { 'company' } else { 'person' })
  # the exceptions that cover the folder of the jobs: this folder itself, one above it, or a pattern such as C:\*\Azlin
  $covers = @(@($set.ExclusionPath) | Where-Object { $_ } | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') } | Where-Object { "$jobs\" -like (($_ -replace '\[', '`[') + '\*') })
  Say 'defender-left-out' ($covers -join '|')
}
Ask {
  $here = @('git', 'cargo', 'node', 'python', 'docker' | Where-Object { Get-Command "$_.exe" -ErrorAction SilentlyContinue | Where-Object { $_.Source -notlike '*\WindowsApps\*' } })
  $where = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
  if ((Test-Path -LiteralPath $where) -and (& $where -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)) { $here += 'msvc' }
  Say 'programs' ($here -join ' ')
}
Ask {
  $task = Get-ScheduledTask -TaskName 'azci-listener' -ErrorAction SilentlyContinue
  Say 'azci' $(if (-not $task) { 'missing' } elseif ([string]$task.State -eq 'Running') { 'runs' } else { 'stopped' })
}
Say 'end' 'yes'
