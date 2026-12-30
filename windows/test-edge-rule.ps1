# Validate the exact helper being shipped without changing the firewall or USB.
#Requires -Version 5.1
param([string] $Helper = "$PSScriptRoot/Edge-Direct.ps1")
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$tokens = $null
$errors = $null
$tree = [System.Management.Automation.Language.Parser]::ParseFile(
    (Resolve-Path -LiteralPath $Helper).Path, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }
# Load the validators and constants without running the helper entry point.
foreach ($node in $tree.EndBlock.Statements) {
    if (($node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
            $node.Name -in 'Get-EdgeRuleDescription', 'Read-EdgeRuleDescription', 'Get-EdgeBlockIssues',
                'ConvertTo-EdgeRanges', 'Assert-EdgeBlock', 'Assert-EdgeFirewallProfiles') -or
        ($node -is [System.Management.Automation.Language.AssignmentStatementAst] -and
            $node.Left.Extent.Text -in '$edgeId', '$remoteRanges', '$owner')) {
        . ([scriptblock]::Create($node.Extent.Text))
    }
}
$device = 'USB\VID_27C0&PID_0859\TEST123456789'
if ($owner -ne 'DirectEdge') { throw 'New shares must not be recorded under an app name.' }
# End on the current owner. The remaining checks use its description.
foreach ($owner in 'Clutch', 'Odyssey', 'DirectEdge') {
    foreach ($binding in 'pending', ([guid]::NewGuid().ToString('D'))) {
        $description = Get-EdgeRuleDescription -DeviceId $device -Binding $binding
        if ($description.Contains('|') -or $description.Length -lt 1 -or $description.Length -ge 10000) {
            throw 'Description violates the Windows FW_RULE specification.'
        }
        foreach ($text in $description, "$owner Edge Direct v1|$device|$binding") {
            $record = Read-EdgeRuleDescription -Text $text
            if ($record.DeviceId -cne $device -or $record.Binding -cne $binding) {
                throw 'Undo did not recover the original controller and binding.'
            }
        }
    }
    foreach ($bad in 'Unrelated rule', "Other Edge Direct v2 / $device / pending",
        "$owner Edge Direct v2 / another-device / pending", "$owner Edge Direct v2 / $device / invalid",
        "$description / extra", "$owner Edge Direct v1|$device|") {
        $rejected = $false
        try { Read-EdgeRuleDescription -Text $bad | Out-Null } catch { $rejected = $true }
        if (-not $rejected) { throw 'Unexpected rule accepted for removal.' }
    }
}
Write-Output 'Edge Direct descriptions passed pending, bound, legacy and invalid-rule checks.'

# Windows PowerShell's NetSecurity labels and the equivalent raw CIM fields.
$usbipd = 'C:\Program Files\usbipd-win\usbipd.exe'
$ruleName = 'DirectEdge.EdgeDirect.7-4'
$ruleLabel = 'DirectEdge Edge Direct (7-4)'
$sample = [pscustomobject]@{
    Enabled = 'True'; Action = 'Block'; Direction = 'Inbound'; Profile = 'Any'
    PrimaryStatus = 'OK'; EnforcementStatus = @('ProfileInactive','Enforced')
    DisplayName = $ruleLabel; Description = $description
}
$application = [pscustomobject]@{Program = $usbipd}
$tcp = [pscustomobject]@{Protocol = 'TCP'; LocalPort = @('3240'); RemotePort = @('Any')}
$addresses = [pscustomobject]@{LocalAddress = @('Any'); RemoteAddress = $remoteRanges}
function Confirm-Fixture {
    param($Candidate = $sample, $Expected = '')
    $issues = @(Get-EdgeBlockIssues $Candidate $application $tcp $addresses)
    if (!$Expected -and !$issues.Count) { return }
    if (!$Expected -or $issues.Count -ne 1 -or !$issues[0].StartsWith("$Expected=")) {
        throw "Expected [$Expected], got [$issues]."
    }
}
Confirm-Fixture
$tcp.Protocol = 6
$application.Program = '%ProgramFiles%\usbipd-win\usbipd.exe'
$addresses.RemoteAddress = @('0:0:0:0:0:0:0:2 - FFFF:FFFF:FFFF:FFFF:FFFF:FFFF:FFFF:FFFF', $remoteRanges[1], $remoteRanges[0])
Confirm-Fixture ([pscustomobject]@{
    Enabled = 1; Action = 4; Direction = 1; Profiles = 0
    PrimaryStatus = 1; EnforcementStatus = [uint16[]]@(1,5)
})
$sample.Profile = 'Domain, Public, Private'
$sample.EnforcementStatus = 'Full'
Confirm-Fixture

function Test-BadFilter {
    param($Filter, $Field, $Value)
    $original = $Filter.$Field
    $Filter.$Field = $Value
    try { Confirm-Fixture -Expected $Field } finally { $Filter.$Field = $original }
}
foreach ($invalid in 'InactiveProfile', 'NotApplicable', 'OptimizedOut', 'Disabled', 'LocalFirewallRulesDisallowed', '') {
    Test-BadFilter $sample EnforcementStatus $invalid
}
Test-BadFilter $sample EnforcementStatus @('Enforced','LocalFirewallRulesDisallowed')
Test-BadFilter $sample EnforcementStatus ([uint16[]]@(1,16))
Test-BadFilter $sample Profile 'Domain, Private'
Test-BadFilter $sample PrimaryStatus 'Inactive'
Test-BadFilter $sample Enabled 'False'
Test-BadFilter $sample Direction 'Outbound'
Test-BadFilter $sample Action 'Allow'
Test-BadFilter $application Program 'D:\usbipd.exe'
Test-BadFilter $tcp Protocol 'UDP'
Test-BadFilter $tcp LocalPort '3241'
Test-BadFilter $tcp RemotePort '3240'
Test-BadFilter $addresses LocalAddress '127.0.0.1'
Test-BadFilter $addresses RemoteAddress @($remoteRanges[0],$remoteRanges[1])
Test-BadFilter $addresses RemoteAddress @($remoteRanges[0],'127.0.0.3-255.255.255.255',$remoteRanges[2])
Test-BadFilter $addresses RemoteAddress 'Any'

# Exercise the real retry loop with no access to Windows services or policies.
$network = @('Domain', 'Private', 'Public' | ForEach-Object {
    [pscustomobject]@{Name=$_; Enabled='True'; AllowLocalFirewallRules='NotConfigured'}
})
function Get-NetFirewallProfile { $network }
function Assert-EdgeFirewall { Assert-EdgeFirewallProfiles }
function Start-Sleep { }
function Get-NetFirewallRule {
    param($PolicyStore, $Name)
    if ($PolicyStore -ne 'ActiveStore' -or $Name -ne $ruleName) { throw 'Unexpected rule lookup.' }
    $script:reads++
    if ($script:reads -ge 3) { $sample }
}
function Get-NetFirewallApplicationFilter { process { $application } }
function Get-NetFirewallPortFilter { process { $tcp } }
function Get-NetFirewallAddressFilter { process { $addresses } }
function Get-NetFirewallInterfaceFilter { process { @{ InterfaceAlias=$interface } } }
function Get-NetFirewallInterfaceTypeFilter { process { @{ InterfaceType='Any' } } }
function Get-NetFirewallServiceFilter { process { @{ Service='Any' } } }
$interface = 'Any'
$script:reads = 0
Assert-EdgeBlock $description
if ($script:reads -ne 3) { throw 'ActiveStore was not rechecked.' }
$interface = 'Wi-Fi'
$failure = ''
try { Assert-EdgeBlock $description } catch { $failure = $_.Exception.Message }
if ($failure -notmatch 'Interface or service restrictions') { throw 'Incomplete block accepted.' }
$interface = 'Any'
$sample.EnforcementStatus = 'ProfileInactive'
$script:reads = 0
$failure = ''
try { Assert-EdgeBlock $description } catch { $failure = $_.Exception.Message }
if ($script:reads -ne 5 -or $failure -notmatch 'EnforcementStatus=\[ProfileInactive\]') {
    throw "No specific diagnosis for inactive block. $failure"
}
$network[2].AllowLocalFirewallRules = 'False'
$failure = ''
try { Assert-EdgeFirewallProfiles } catch { $failure = $_.Exception.Message }
if ($failure -notmatch 'blocks local firewall rules on Public') { throw 'Ignored policy conflict.' }
Write-Output 'Edge Direct enforcement, profile policy, network scope, retry and diagnostic checks passed.'
