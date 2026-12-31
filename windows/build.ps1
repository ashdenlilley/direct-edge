# Builds dist\Direct-Edge-Setup.exe. Run it on Windows with Rust, Node.js and NSIS.
#
# The driver is only a text file that points to Microsoft's WinUSB, but Windows
# still wants a signature on it. Each build makes a certificate, signs this one
# driver and destroys the key. The installer has to make the PC trust that
# certificate, and without the key nobody can ever sign anything else with it.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$out = Join-Path $root 'target\driver'
$driver = Join-Path $out 'direct-edge'
Push-Location $root
try {
    $version = (Get-Content package.json -Raw | ConvertFrom-Json).version
    Remove-Item $out, dist\Direct-Edge-Setup.exe -Recurse -Force -ErrorAction Ignore
    New-Item $out, dist -ItemType Directory -Force | Out-Null

    # Include the C runtime, so the program starts on a PC that doesn't have it.
    cargo rustc --release --locked --bin direct-edge-driver -- -C target-feature=+crt-static
    if ($LASTEXITCODE) { throw 'Cargo failed.' }
    $program = Join-Path $out 'direct-edge-driver.exe'
    Copy-Item target\release\direct-edge-driver.exe $program
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($program)) -cmatch 'VCRUNTIME140') {
        throw 'The driver program needs the Visual C++ runtime.'
    }
    node scripts/licences.mjs (Join-Path $out 'Licences.html')
    if ($LASTEXITCODE) { throw 'The licence list failed.' }

    # The first line makes every build's file different. The installer uses it to
    # tell its own driver from an older one.
    $made = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=Direct Edge touch driver' `
        -CertStoreLocation Cert:\CurrentUser\My -KeyExportPolicy NonExportable `
        -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -NotAfter (Get-Date).AddYears(30)
    $key = "Cert:\CurrentUser\My\$($made.Thumbprint)"
    try {
        $certificate = Get-Item $key
        $date = [DateTime]::UtcNow.ToString('MM/dd/yyyy', [Globalization.CultureInfo]::InvariantCulture)
        $inf = (Get-Content windows\direct-edge.inf -Raw) -replace 'DriverVer=.*', "DriverVer=$date,$version.0"
        $inf = "; Build $($certificate.Thumbprint)`n$inf" -replace '\r?\n', "`r`n"
        [IO.File]::WriteAllText("$driver.inf", $inf, [Text.Encoding]::ASCII)

        New-FileCatalog -Path "$driver.inf" -CatalogFilePath "$driver.cat" -CatalogVersion 2.0 | Out-Null
        # Its status is an error here, because this PC doesn't trust the certificate.
        $signed = Set-AuthenticodeSignature "$driver.cat" -Certificate $certificate -HashAlgorithm SHA256
        if ($signed.SignerCertificate.Thumbprint -ne $certificate.Thumbprint) {
            throw "The driver couldn't be signed. $($signed.StatusMessage)"
        }
        [IO.File]::WriteAllBytes("$driver.cer", $certificate.RawData)
    } finally {
        Remove-Item $key -DeleteKey
    }

    $nsis = Get-Command makensis, "${env:ProgramFiles(x86)}\NSIS\makensis.exe" -ErrorAction Ignore |
        Select-Object -First 1
    if (-not $nsis) { throw 'Install NSIS from https://nsis.sourceforge.io first.' }
    & $nsis -V2 -WX "-DVERSION=$version" windows\setup.nsi
    if ($LASTEXITCODE) { throw 'NSIS failed.' }
    Get-Item dist\Direct-Edge-Setup.exe
} finally {
    Pop-Location
}
