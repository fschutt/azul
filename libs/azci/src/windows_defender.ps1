# The one exception that azci can make in Microsoft Defender: the folder in which it runs the programs of other machines, for example
# C:\ProgramData\Azlin\azci\jobs. `azci native server --defender` starts this script, for -LeaveOut after a yes at the keyboard.
#   -LeaveOut  makes the exception, when only administrators, the system and the service of azci may write in that folder
#   -Back      takes it out again
#   -Undo      the same, and a machine without it is fine; `azci native server --undo` uses this
# The file `defender-left-out` in the folder of azci says that azci made the exception. One that an administrator made has no such file, and stays.
# After each change the list of Defender is read again, and a change that did not take is an error.
param([switch]$LeaveOut, [switch]$Back, [switch]$Undo)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
function Stop-With([string]$Why) { [Console]::Error.WriteLine("AzCI: $Why"); exit 4 }

$store = [Environment]::GetEnvironmentVariable('AZCI_HOME', 'Machine')
if (-not $store) { if ($Undo) { exit 0 }; Stop-With 'this machine is no server of a network yet: azci native server --join NAME --at IP' }
$jobs = Join-Path $store 'jobs'
$note = Join-Path (Split-Path -Parent $store) 'defender-left-out'
function Test-LeftOut { @((Get-MpPreference).ExclusionPath) -contains $jobs }

if ($LeaveOut) {
  # a program that somebody else could put there would be hidden from Defender as well
  $service = Get-LocalUser -Name 'azci' -ErrorAction SilentlyContinue
  $may = @('S-1-5-18', 'S-1-5-32-544') + @($service | ForEach-Object { $_.SID.Value })
  # write, append, delete a child, delete, change the rights, take ownership
  $change = 0x2 -bor 0x4 -bor 0x40 -bor 0x10000 -bor 0x40000 -bor 0x80000
  foreach ($folder in @((Split-Path -Parent $store), $store, $jobs)) {
    $item = Get-Item -LiteralPath $folder -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { Stop-With "$folder is a link: nothing was changed" }
    # the owner of a folder may change its rights. After an undo and a new set-up this is an account that is gone, so the administrators become the owner
    icacls.exe $folder /setowner '*S-1-5-32-544' /Q | Out-Null
    if ($LASTEXITCODE -ne 0) { Stop-With "$folder does not get administrators as its owner: nothing was changed at Defender" }
    $acl = (Get-Item -LiteralPath $folder -Force).GetAccessControl('Access, Owner')
    $who = @($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value)
    $who += @($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]) | Where-Object { [string]$_.AccessControlType -eq 'Allow' -and ([int]$_.FileSystemRights -band $change) } | ForEach-Object { $_.IdentityReference.Value })
    $others = @($who | Where-Object { $may -notcontains $_ } | Select-Object -Unique)
    if ($others.Count -gt 0) { Stop-With "others may write in ${folder}: $($others -join ', '). Nothing was changed" }
  }
  Set-Content -LiteralPath $note -Value $jobs -Encoding ASCII
  Add-MpPreference -ExclusionPath $jobs
  if (-not (Test-LeftOut)) {
    Remove-Item -LiteralPath $note -Force
    Stop-With 'Defender did not take the exception'
  }
  exit 0
}
if ($Back -or $Undo) {
  if (-not (Test-Path -LiteralPath $note)) {
    if ($Undo) { exit 0 }
    Stop-With "azci did not make this exception. Take it out under Windows Security, or with: Remove-MpPreference -ExclusionPath '$jobs'"
  }
  if (Test-LeftOut) { Remove-MpPreference -ExclusionPath $jobs }
  if (Test-LeftOut) { Stop-With 'Defender kept the exception' }
  Remove-Item -LiteralPath $note -Force
}
exit 0
