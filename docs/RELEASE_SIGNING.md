# Windows Release Code Signing (`omamic`)

Authenticode signing is required for production Windows releases so users do not encounter Windows Defender SmartScreen "Unknown Publisher" warnings or unsigned binary blocks in enterprise environments.

## Signing Order

Sign binaries **before** wrapping them into the MSI, sign the MSI **before** wrapping it into the Burn bundle, and sign the Burn bundle last:

1. Build and sign `omamic.exe` + `omamicw.exe`
2. Build `omamic-x64.msi` (`build-msi.ps1 -MsiOnly`) and run `wix msi validate`
3. Sign `omamic-x64.msi`
4. Build `omamic-setup-x64.exe` from the signed MSI (`build-msi.ps1 -BundleOnly -MsiPath dist/omamic-x64.msi`)
5. Sign `omamic-setup-x64.exe`

`.forgejo/workflows/release.yml` implements this exact order in its Windows release job. The embedded MSI in the Burn bundle is therefore signed before Burn packaging.

Always timestamp signatures with an RFC 3161 server (for example `http://timestamp.digicert.com`) so signatures remain valid after the signing certificate expires.

## Supported CI Signing Configuration (`SIGNING_CERT_PFX` + `SIGNING_CERT_PASSWORD`)

The release workflow currently implements PFX-based signing with Windows SDK `signtool.exe`:

- `SIGNING_CERT_PFX`: base64-encoded `.pfx`/`.p12` Authenticode code-signing certificate (including private key)
- `SIGNING_CERT_PASSWORD`: password for that PFX file

No other signing environment variables are consumed by `.forgejo/workflows/release.yml`.

### Fail-Closed Behavior

- If neither `SIGNING_CERT_PFX` nor `SIGNPATH_API_TOKEN` is configured, the Windows release job **fails** unless the repository variable `ALLOW_UNSIGNED_RELEASE=true` is explicitly set.
- If `SIGNPATH_API_TOKEN` is configured, the Windows release job **fails** with a clear error because SignPath submission is not implemented in this workflow, unless `ALLOW_UNSIGNED_RELEASE=true` is explicitly set.
- Setting `ALLOW_UNSIGNED_RELEASE=true` makes unsigned publication an explicit opt-out; it must not be used for production releases.
- A configured `SIGNING_CERT_PFX` without `SIGNING_CERT_PASSWORD` fails.

Tagged production releases should configure `SIGNING_CERT_PFX` and `SIGNING_CERT_PASSWORD` (and leave `ALLOW_UNSIGNED_RELEASE` unset).

## SmartScreen Reputation Notes

- **Standard OV certificates** build SmartScreen reputation gradually per publisher/binary across installs.
- **EV certificates / cloud HSM signing** provide higher initial trust and protect private keys in FIPS 140-2 Level 3 HSMs (keys never touch CI runners or developer laptops).
- **Consistent Publisher / Subject**: keep the certificate subject name stable across releases so reputation carries forward across upgrades alongside the locked WiX `UpgradeCode` GUIDs.

## Future Managed Signing Options (Not Implemented in Workflow Yet)

The workflow does not yet submit artifacts to SignPath Foundation or Azure Artifact Signing / Trusted Signing. If those services are added later, update this document and `.forgejo/workflows/release.yml` together; do not configure `SIGNPATH_API_TOKEN` expecting it to sign today.

## Verification Command (Windows)

Verify every released binary and installer before publishing checksums:

```powershell
foreach ($File in @("omamic.exe", "omamicw.exe", "omamic-x64.msi", "omamic-setup-x64.exe")) {
    $Sig = Get-AuthenticodeSignature -FilePath $File
    Write-Host ("{0}: {1} ({2})" -f $File, $Sig.Status, $Sig.SignerCertificate.Subject)
    if ($Sig.Status -ne "Valid") {
        throw "Invalid Authenticode signature on $File"
    }
}
```
