# Read-only. Embedded in each app. No arguments, setup actions or elevation.
# Reject ambiguity even if a different controller is unplugged but still shared.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$usbipd = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'usbipd-win\usbipd.exe'
$edgeId = '^USB\\VID_27C0&PID_0859\\[^\\|\r\n]+$'
$remoteRanges = @('0.0.0.0-127.0.0.0', '127.0.0.2-255.255.255.255', '::2-ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff')

function Read-VerifiedController {
    foreach ($key in 'Devices', 'Policy') {
        $expected = if ($key -eq 'Devices') { 1 } else { 0 }
        if ((Get-Item -LiteralPath "HKLM:\SOFTWARE\usbipd-win\$key").SubKeyCount -ne $expected) {
            throw 'Dedicated share required'
        }
    }
    $json = & $usbipd state
    if ($LASTEXITCODE -ne 0) { throw 'Service state unavailable' }
    $state = ($json -join [Environment]::NewLine) | ConvertFrom-Json
    $candidates = @($state.Devices | Where-Object { $_.InstanceId -match $edgeId })
    $shared = @($state.Devices | Where-Object { $_.PersistedGuid })
    if ($shared.Count -ne 1 -or $candidates.Count -ne 1 -or
        $candidates[0].InstanceId -ne $shared[0].InstanceId -or $shared[0].IsForced -or
        $shared[0].BusId -notmatch '\A[1-9][0-9]{0,4}-[1-9][0-9]{0,4}\z') {
        throw 'Ambiguous Edge'
    }
    if ($shared[0].ClientIPAddress) { throw 'Busy' }
    $guid = ([guid]$shared[0].PersistedGuid).ToString('D')
    if ($guid -eq [guid]::Empty.ToString()) { throw 'Missing binding' }
    [pscustomobject]@{ instance = $shared[0].InstanceId; bus = $shared[0].BusId; binding = $guid }
}

# The same endpoint normalization and effective-filter checks used at setup.
function ConvertTo-EdgeRanges {
    param([string[]] $Ranges)
    $pairs = foreach ($pair in (($Ranges -join ',') -split ',')) {
        $ends = @($pair -split '-')
        if ($ends.Count -ne 2 -or $pair -match '[^a-f0-9:.\s-]') { return 'invalid' }
        $addresses = foreach ($end in $ends) {
            try { [Net.IPAddress]::Parse($end.Trim()).ToString() } catch { return 'invalid' }
        }
        $addresses -join '-'
    }
    ($pairs | Sort-Object) -join ','
}

function Get-EdgeBlockIssues {
    param($Rule, $App, $Port, $Address)
    if ([string]$Rule.Enabled -notin 'True', '1') { "Enabled=[$($Rule.Enabled)]" }
    if ([string]$Rule.Action -notin 'Block', '4') { "Action=[$($Rule.Action)]" }
    if ([string]$Rule.Direction -notin 'Inbound', '1') { "Direction=[$($Rule.Direction)]" }
    $profiles = if ($Rule.PSObject.Properties['Profile']) { $Rule.Profile } else { $Rule.Profiles }
    $names = (($profiles -join ',') -split ',\s*' | Sort-Object) -join ','
    if ($names -notin 'Any', '0', '7', 'Domain,Private,Public') { "Profile=[$names]" }
    if ([string]$Rule.PrimaryStatus -notin 'OK', '1') { "PrimaryStatus=[$($Rule.PrimaryStatus)]" }
    # NetSecurity displays Enforced / ProfileInactive. The underlying CIM
    # values are Full (1) / InactiveProfile (5). Require positive enforcement.
    $states = @(($Rule.EnforcementStatus -join ',') -split ',\s*')
    $applied = @($states | Where-Object { $_ -in 'Enforced', 'Full', '1' })
    $inactive = @($states | Where-Object { $_ -in 'ProfileInactive', 'InactiveProfile', '5' })
    if (!$applied.Count -or $applied.Count + $inactive.Count -ne $states.Count) {
        "EnforcementStatus=[$($states -join ', ')] (need Enforced)"
    }
    $path = [string]$App.Program
    if ($path -ine $usbipd -and $path -ine '%ProgramFiles%\usbipd-win\usbipd.exe') { "Program=[$path]" }
    if ([string]$Port.Protocol -notin 'TCP', '6') { "Protocol=[$($Port.Protocol)]" }
    if (($Port.LocalPort -join ',') -ne '3240') { "LocalPort=[$($Port.LocalPort)]" }
    if (($Port.RemotePort -join ',') -ne 'Any') { "RemotePort=[$($Port.RemotePort)]" }
    if (($Address.LocalAddress -join ',') -ne 'Any') { "LocalAddress=[$($Address.LocalAddress)]" }
    if ((ConvertTo-EdgeRanges $Address.RemoteAddress) -ne (ConvertTo-EdgeRanges $remoteRanges)) {
        "RemoteAddress=[$($Address.RemoteAddress -join ', ')]"
    }
}

try {
    $version = (Get-Item -LiteralPath $usbipd).VersionInfo
    if ($version.FileMajorPart -ne 5 -or $version.FileMinorPart -ne 3 -or $version.FileBuildPart -ne 0) {
        throw 'Check version'
    }
    $service = Get-CimInstance -ClassName Win32_Service -Filter "Name='usbipd'"
    if ($service.State -ne 'Running' -or $service.PathName.Trim() -ne ('"{0}" server' -f $usbipd)) {
        throw 'Unexpected service'
    }
    $listeners = @(Get-NetTCPConnection -State Listen -LocalPort 3240)
    if (!$listeners.Count -or @($listeners | Where-Object { $_.OwningProcess -ne $service.ProcessId }).Count) {
        throw 'Unexpected listener'
    }
    $edge = Read-VerifiedController
    $profiles = @(Get-NetFirewallProfile -PolicyStore ActiveStore)
    if ($profiles.Count -ne 3 -or @($profiles | Where-Object {
        [string]$_.Enabled -notin 'True','1' -or [string]$_.AllowLocalFirewallRules -in 'False','0'
    }).Count) { throw 'Inactive firewall policy' }

    # Clutch and Odyssey rules predate DirectEdge. Exactly one may exist.
    $rules = @(Get-NetFirewallRule -PolicyStore ActiveStore -Name 'DirectEdge.EdgeDirect.*','Clutch.EdgeDirect.*','Odyssey.EdgeDirect.*' -ErrorAction SilentlyContinue)
    if ($rules.Count -ne 1) { throw 'Ambiguous rule' }
    $rule = $rules[0]
    $owner = $rule.Name.Split('.')[0]
    if ($owner -notin 'DirectEdge','Clutch','Odyssey' -or
        $rule.Name -ne "$owner.EdgeDirect.$($edge.bus)" -or
        $rule.DisplayName -ne "$owner Edge Direct ($($edge.bus))" -or
        $rule.Description -ne "$owner Edge Direct v2 / $($edge.instance) / $($edge.binding)") {
        throw 'Identity changed'
    }
    $apps = @($rule | Get-NetFirewallApplicationFilter)
    $ports = @($rule | Get-NetFirewallPortFilter)
    $addresses = @($rule | Get-NetFirewallAddressFilter)
    if ($apps.Count -ne 1 -or $ports.Count -ne 1 -or $addresses.Count -ne 1) { throw 'Unexpected filters' }
    $issues = @(Get-EdgeBlockIssues $rule $apps[0] $ports[0] $addresses[0])
    if ($issues.Count) { throw 'Ineffective block' }
    if ((($rule | Get-NetFirewallInterfaceFilter).InterfaceAlias -join ',') -ne 'Any' -or
        (($rule | Get-NetFirewallInterfaceTypeFilter).InterfaceType -join ',') -ne 'Any' -or
        ($rule | Get-NetFirewallServiceFilter).Service -ne 'Any') { throw 'Restricted block' }

    $tcp = [Net.Sockets.TcpClient]::new()
    try { $tcp.Connect('127.0.0.1', 3240) } finally { $tcp.Dispose() }
    $again = Read-VerifiedController
    if ($edge.bus -ne $again.bus -or $edge.instance -ne $again.instance -or $edge.binding -ne $again.binding) {
        throw 'Identity changed'
    }
    [ordered]@{ owner=$owner; instance=$edge.instance; bus=$edge.bus; binding=$edge.binding } | ConvertTo-Json -Compress
} catch {
    if ($_.Exception.Message -eq 'Busy') { Write-Output 'busy' } else { Write-Output 'unverified' }
}
