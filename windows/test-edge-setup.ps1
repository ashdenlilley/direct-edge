#Requires -Version 5.1
# Run the helper's setup and undo paths against an in-memory USB service and rule store.
param([string] $Helper = "$PSScriptRoot/Edge-Direct.ps1")
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$tokens = $null
$errors = $null
$tree = [System.Management.Automation.Language.Parser]::ParseFile(
    (Resolve-Path -LiteralPath $Helper).Path, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }

# Skip the installer, UAC, platform checks and interactive launcher. Include
# the production identity, share validation and confirmation logic unchanged.
$BusId = '7-4'
$usbipd = 'Invoke-FakeUsbipd'
$start = $null
foreach ($node in $tree.EndBlock.Statements) {
    if ($node -is [System.Management.Automation.Language.FunctionDefinitionAst]) {
        . ([scriptblock]::Create($node.Extent.Text))
    } elseif ($node -is [System.Management.Automation.Language.AssignmentStatementAst]) {
        if ($node.Left.Extent.Text -in '$edgeId', '$owner', '$ruleName', '$ruleLabel', '$remoteRanges') {
            . ([scriptblock]::Create($node.Extent.Text))
        }
        if ($node.Left.Extent.Text -eq '$existing') { $start = $node.Extent.StartOffset }
    }
}
if ($null -eq $start) { throw 'Could not locate the setup entry point.' }
$body = $tree.Extent.Text.Substring($start)
if ($body -match 'TcpClient|Start-Process|\.exe\b') { throw 'Unmocked system operation in setup.' }
$run = [scriptblock]::Create('[CmdletBinding(SupportsShouldProcess)] param()' + [Environment]::NewLine + $body)

function New-Fixture {
    @{
        Rule = $null
        SecondRule = $null
        Edge = [pscustomobject]@{
            BusId = $BusId
            InstanceId = 'USB\VID_27C0&PID_0859\TEST123456789'
            PersistedGuid = $null
            ClientIPAddress = $null
            IsForced = $false
        }
        OtherShares = 0
        SecondEdge = $false
        Policies = 0
        RejectCheck = 0
        Checks = 0
        Loopback = $false
        Changes = @()
        Confirm = $BusId
    }
}
function Read-Host { $pc.Confirm }
function Get-Item {
    param($LiteralPath)
    switch ($LiteralPath) {
        'HKLM:\SOFTWARE\usbipd-win\Devices' {
            @{ SubKeyCount = $pc.OtherShares + [int][bool]$pc.Edge.PersistedGuid }
        }
        'HKLM:\SOFTWARE\usbipd-win\Policy' { @{ SubKeyCount = $pc.Policies } }
        default { throw "Unexpected registry access $LiteralPath" }
    }
}
function Invoke-FakeUsbipd {
    $script:LASTEXITCODE = 0
    switch ($args -join ' ') {
        'state' {
            $list = @($pc.Edge)
            if ($pc.SecondEdge) {
                $extra = $pc.Edge.psobject.Copy()
                $extra.BusId = '8-1'
                $extra.InstanceId += 'SECOND'
                $list += $extra
            }
            @{Devices = $list} | ConvertTo-Json -Depth 4
        }
        "bind --busid $BusId" {
            if (-not $pc.Loopback) { throw 'Bound before the local USB service test.' }
            $pc.Changes += 'bind'
            $pc.Edge.PersistedGuid = [guid]::NewGuid().ToString('D')
        }
        "unbind --guid $($pc.Edge.PersistedGuid)" {
            $pc.Changes += 'unbind'
            $pc.Edge.PersistedGuid = $null
        }
        default { throw "Unexpected USB operation $args" }
    }
}
function Get-NetFirewallRule {
    param($Name, $PolicyStore)
    if ($Name -notin "DirectEdge.EdgeDirect.$BusId", "Clutch.EdgeDirect.$BusId", "Odyssey.EdgeDirect.$BusId" -or
        $PolicyStore -ne 'PersistentStore') { throw 'Wrong rule lookup.' }
    $pc.Rule, $pc.SecondRule | Where-Object { $_ -and $_.Name -eq $Name }
}
function New-NetFirewallRule {
    param($Name, $DisplayName, $Description)
    if ($Name -ne "DirectEdge.EdgeDirect.$BusId") { throw 'New share recorded under an app name.' }
    $pc.Changes += 'create'
    $pc.Rule = [pscustomobject]@{ Name = $Name; DisplayName = $DisplayName; Description = $Description }
}
function Set-NetFirewallRule {
    param($Name, $Description)
    $pc.Changes += 'record'
    if ($Name -ne $pc.Rule.Name) { throw 'Wrong rule update.' }
    $pc.Rule.Description = $Description
}
function Remove-NetFirewallRule {
    param($Name, $PolicyStore)
    if ($Name -ne $pc.Rule.Name -or $PolicyStore -ne 'PersistentStore') { throw 'Wrong rule removal.' }
    if ($pc.Edge.PersistedGuid) { throw 'Removed the block before the share.' }
    $pc.Changes += 'remove'
    $pc.Rule = $null
}
function Assert-EdgeFirewall {}
function Assert-EdgeBlock {
    param($ExpectedDescription)
    if ($ExpectedDescription -cne $pc.Rule.Description) { throw 'Unexpected block identity.' }
    $pc.Checks++
    if ($pc.Checks -eq $pc.RejectCheck) { throw 'Simulated inactive rule.' }
}
function Test-EdgeLoopback {
    if (-not $pc.Checks) { throw 'Tested loopback before verifying the firewall.' }
    $pc.Loopback = $true
}
function Invoke-TestSetup {
    param([string] $Reject = '', [switch] $Undo)
    $Setup = -not $Undo
    $before = $pc.Changes.Count
    try {
        & $run -Confirm:$false -WarningAction SilentlyContinue | Out-Null
    } catch {
        if (-not $Reject -or $_.Exception.Message -notmatch $Reject) { throw }
        if ($Reject -ne 'Simulated' -and $pc.Changes.Count -ne $before) { throw 'Unsafe setup mutation.' }
        return
    }
    if ($Reject) { throw "Setup unexpectedly succeeded, expected $Reject." }
}

# A failed first check must leave only a pending block. A failed final
# check must keep the exact binding. Retrying either cannot duplicate it.
foreach ($failure in 0, 1, 2) {
    $pc = New-Fixture
    $pc.RejectCheck = $failure
    if ($failure) {
        Invoke-TestSetup -Reject 'Simulated'
        $expected = if ($failure -eq 1) { 'create' } else { 'create,bind,record' }
        if (($pc.Changes -join ',') -ne $expected) { throw "Wrong state after check $failure." }
    }
    Invoke-TestSetup
    $checks = $pc.Checks
    Invoke-TestSetup
    if ($checks -lt 2 -or $pc.Checks -le $checks -or ($pc.Changes -join ',') -ne 'create,bind,record' -or
        (Read-EdgeRuleDescription $pc.Rule.Description).Binding -ne $pc.Edge.PersistedGuid) {
        throw 'Expected a single share and verified retries.'
    }
}

$pc.Edge.ClientIPAddress = '127.0.0.1'
Invoke-TestSetup -Reject 'verify the selected share'
$pc.Edge.ClientIPAddress = $null
$pc.Edge.PersistedGuid = [guid]::NewGuid().ToString('D')
Invoke-TestSetup -Reject 'share ID changed'
$pc = New-Fixture
$pc.RejectCheck = 1
Invoke-TestSetup -Reject 'Simulated'
$pc.RejectCheck = 2
Invoke-TestSetup -Reject 'Simulated'
if (($pc.Changes -join ',') -ne 'create') { throw 'Retry bound before verification.' }
$pc.Edge.InstanceId += 'OTHER'
Invoke-TestSetup -Reject 'different Edge'
$pc.Edge.InstanceId = (Read-EdgeRuleDescription $pc.Rule.Description).DeviceId
$pc.Edge.PersistedGuid = [guid]::NewGuid().ToString('D')
Invoke-TestSetup -Reject 'usbipd Devices'
$pc.Edge.PersistedGuid = $null
$pc.Rule.DisplayName = 'Unrelated rule'
Invoke-TestSetup -Reject 'matching Edge Direct rule'
$pc = New-Fixture
$pc.SecondEdge = $true
Invoke-TestSetup -Reject 'exactly one matching'
$pc = New-Fixture
$pc.OtherShares = 1
Invoke-TestSetup -Reject 'usbipd Devices'
$pc = New-Fixture
$pc.Policies = 1
Invoke-TestSetup -Reject 'usbipd Policy'
$pc = New-Fixture
$pc.Confirm = '7-5'
Invoke-TestSetup -Reject 'cancel'

# A share from any version of the helper is rechecked in place, then removed
# under its own name. Neither step may rebind it or rename its rule.
function New-SharedFixture {
    param([string] $Name, [int] $Version = 2)
    $shared = New-Fixture
    $shared.Edge.PersistedGuid = [guid]::NewGuid().ToString('D')
    $separator = if ($Version -eq 1) { '|' } else { ' / ' }
    $shared.Rule = [pscustomobject]@{
        Name = "$Name.EdgeDirect.$BusId"
        DisplayName = "$Name Edge Direct ($BusId)"
        Description = "$Name Edge Direct v$Version", $shared.Edge.InstanceId, $shared.Edge.PersistedGuid -join $separator
    }
    $shared
}
foreach ($name in 'DirectEdge', 'Clutch', 'Odyssey') {
    $pc = New-SharedFixture $name
    $saved = $pc.Rule.Description
    Invoke-TestSetup
    if ($pc.Changes.Count -or !$pc.Checks -or $pc.Rule.Description -cne $saved) {
        throw "Rechecking a $name share changed it."
    }
    $pc.Edge.ClientIPAddress = '127.0.0.1'
    Invoke-TestSetup -Undo -Reject 'still attached'
    $pc.Edge.ClientIPAddress = $null
    $pc.Confirm = '7-5'
    Invoke-TestSetup -Undo -Reject 'cancel'
    $pc.Confirm = $BusId
    Invoke-TestSetup -Undo
    if (($pc.Changes -join ',') -ne 'unbind,remove') { throw "Wrong removal of a $name share." }
    Invoke-TestSetup -Undo -Reject 'matching Edge Direct rule'

    $pc = New-SharedFixture $name -Version 1
    Invoke-TestSetup -Reject 'Older setup'
    Invoke-TestSetup -Undo
    if (($pc.Changes -join ',') -ne 'unbind,remove') { throw "Wrong removal of a v1 $name share." }
}
$pc = New-SharedFixture 'Clutch'
$pc.SecondRule = (New-SharedFixture 'Odyssey').Rule
Invoke-TestSetup -Reject 'matching Edge Direct rule'
Invoke-TestSetup -Undo -Reject 'matching Edge Direct rule'
$pc = New-SharedFixture 'Clutch'
$pc.Rule.Description = (New-SharedFixture 'Odyssey').Rule.Description
Invoke-TestSetup -Undo -Reject 'Unrecognised'
# A pending block goes only once nothing is shared.
$pc = New-SharedFixture 'Clutch'
$pc.Rule.Description = $pc.Rule.Description.Replace($pc.Edge.PersistedGuid, 'pending')
Invoke-TestSetup -Undo -Reject 'usbipd Devices'
$pc.Edge.PersistedGuid = $null
Invoke-TestSetup -Undo
if (($pc.Changes -join ',') -ne 'remove') { throw 'Wrong removal of a pending block.' }
Write-Output 'Edge Direct setup and undo passed fresh, retained, earlier owner and conflict checks.'
