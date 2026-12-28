# Closes one way in of this Windows machine in its firewall: the rules that let everybody in on these ports are switched off, and none is deleted.
# `azci native server --close` starts it, after a yes. It prints the names of the rules: Enable-NetFirewallRule takes them back.
param([Parameter(Mandatory = $true)][int[]]$Port)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$rules = @(Get-NetFirewallPortFilter -Protocol TCP | Where-Object { $of = @($_.LocalPort); @($Port | Where-Object { $of -contains [string]$_ }).Count -gt 0 } | Get-NetFirewallRule |
  Where-Object { [string]$_.Enabled -eq 'True' -and [string]$_.Direction -eq 'Inbound' -and [string]$_.Action -eq 'Allow' })
foreach ($rule in $rules) {
  Disable-NetFirewallRule -Name $rule.Name
  [Console]::Out.WriteLine("AZ-closed=$($rule.Name)")
}
exit 0
