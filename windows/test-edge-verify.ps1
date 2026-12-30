#Requires -Version 5.1
# Validate the exact embedded inspection without contacting a real service.
param([string] $Verifier = "$PSScriptRoot/Verify-Edge.ps1")
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$tokens = $null
$errors = $null
$tree = [System.Management.Automation.Language.Parser]::ParseFile(
    (Resolve-Path -LiteralPath $Verifier).Path, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }
$source = $tree.Extent.Text
$source = $source -replace '(?m)^\$usbipd = Join-Path .*', '$usbipd = "Invoke-FixtureUsb"'
$source = $source.Replace('[Net.Sockets.TcpClient]::new()', '(New-FixtureClient)')
if ($source -match 'Net.Sockets|Start-Process|bind --|unbind --|New-NetFirewall|Set-NetFirewall|Remove-NetFirewall|RunAs') {
    throw 'Unexpected system operation'
}
$run = [scriptblock]::Create($source)
function Get-Item {
    param($LiteralPath)
    switch ($LiteralPath) {
        'HKLM:\SOFTWARE\usbipd-win\Devices' { @{ SubKeyCount = 1 } }
        'HKLM:\SOFTWARE\usbipd-win\Policy' { @{ SubKeyCount = 0 } }
        'Invoke-FixtureUsb' { @{ VersionInfo = @{ FileMajorPart=5; FileMinorPart=3; FileBuildPart=0 } } }
        default { throw 'Unexpected read' }
    }
}
function Get-CimInstance {
    @{ State='Running'; PathName='"Invoke-FixtureUsb" server'; ProcessId=1200 }
}
function Get-NetTCPConnection { @{ OwningProcess = 1200 } }
function Invoke-FixtureUsb {
    if ($args.Count -ne 1 -or $args[0] -ne 'state') { throw 'Only state inspection is permitted' }
    $script:LASTEXITCODE = 0
    $machine.reads++
    $device = [pscustomobject]@{
        BusId='3-2'; InstanceId='USB\VID_27C0&PID_0859\EG123';
        PersistedGuid='8b362ad5-a405-45a3-96f3-0ed0156bd413'
        ClientIPAddress=$machine.busy; IsForced=$false
    }
    if ($machine.reads -eq 2 -and $machine.changed) { $device.InstanceId += 'MOVED' }
    $list = @($device)
    if ($machine.second) { $list += $device }
    @{Devices=$list} | ConvertTo-Json -Depth 3
}
function Get-NetFirewallProfile {
    1..3 | ForEach-Object { [pscustomobject]@{Enabled=$machine.firewall;AllowLocalFirewallRules=$true} }
}
function Get-NetFirewallRule {
    param($PolicyStore, $Name)
    if ($PolicyStore -ne 'ActiveStore') { throw 'Unexpected rule store' }
    foreach ($owner in $machine.owner) {
        if (!@($Name | Where-Object { "$owner.EdgeDirect.3-2" -like $_ }).Count) { continue }
        [pscustomobject]@{
            Name="$owner.EdgeDirect.3-2";DisplayName="$owner Edge Direct (3-2)";
            Description="$owner Edge Direct v2 / USB\VID_27C0&PID_0859\EG123 / 8b362ad5-a405-45a3-96f3-0ed0156bd413"
            Enabled='True'; Action=$machine.action; Direction='Inbound'; Profile='Any'
            PrimaryStatus='OK'; EnforcementStatus=@('ProfileInactive','Enforced')
        }
    }
}
function Get-NetFirewallApplicationFilter { @{ Program='Invoke-FixtureUsb' } }
function Get-NetFirewallPortFilter { @{ Protocol='TCP'; LocalPort='3240'; RemotePort='Any' } }
function Get-NetFirewallAddressFilter { @{ LocalAddress='Any'; RemoteAddress=$remoteRanges } }
function Get-NetFirewallInterfaceFilter { @{ InterfaceAlias=$machine.iface } }
function Get-NetFirewallInterfaceTypeFilter { @{ InterfaceType='Any' } }
function Get-NetFirewallServiceFilter { @{ Service='Any' } }
function New-FixtureClient {
    $mock = [pscustomobject]@{}
    $mock | Add-Member -MemberType ScriptMethod -Name Connect -Value {
        if ($args[0] -ne '127.0.0.1' -or $args[1] -ne 3240) {throw 'Unexpected endpoint'}
        if (!$machine.loopback) {throw 'No connection'}
    }
    $mock | Add-Member -MemberType ScriptMethod -Name Dispose -Value {}
    return $mock
}
function Assert-Verification {
    param($Changes, $Expected='unverified')
    $machine = @{ reads=0; owner='DirectEdge'; action='Block'; busy=$null; firewall=$true; second=$false;
        changed=$false; loopback=$true; iface='Any' }
    foreach ($key in $Changes.Keys) { $machine[$key]=$Changes[$key] }
    $result = & $run
    if ($Expected -eq 'accepted') {
        if ($machine.reads -ne 2 -or ($result | ConvertFrom-Json).owner -ne $machine.owner) {
            throw "Expected a verified controller for $($machine.owner), got $result"
        }
    } elseif ($result -ne $Expected) { throw "Expected $Expected, got $result" }
}
Assert-Verification @{} 'accepted'
Assert-Verification @{owner='Clutch'} 'accepted'
Assert-Verification @{owner='Odyssey'} 'accepted'
Assert-Verification @{owner=@('Clutch','DirectEdge')}
Assert-Verification @{busy='127.0.0.1'} 'busy'
Assert-Verification @{owner='Other'}
Assert-Verification @{action='Allow'}
Assert-Verification @{firewall=$false}
Assert-Verification @{changed=$true}
Assert-Verification @{second=$true}
Assert-Verification @{loopback=$false}
Assert-Verification @{iface='Wi-Fi'}
Write-Output 'Edge inspection passed every owner, busy, changed, ambiguous, firewall and loopback cases.'
