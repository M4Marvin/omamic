# Windows Release Code Signing (`omamic`)

Authenticode signing is required for production Windows releases so users do not encounter Windows Defender SmartScreen "Unknown Publisher" warnings or unsigned binary blocks in enterprise environments.

## What Must Be Signed

Sign binaries **before** wrapping them into the MSI, sign the MSI **before** wrapping it into the Burn bundle, and sign the Burn engine + final bundle:

1. `omamic.exe`
2. `omamicw.exe`
3. `omamic-x64.msi`
4. `omamic-setup-x64.exe` (both the detached Burn engine via `wix burn detach`/`reattach` and the final executable)

Always timestamp signatures with an RFC 3161 server (for example `http://timestamp.digicert.com` or `http://timestamp.acs.microsoft.com`) so signatures remain valid after the signing certificate expires.

## SmartScreen Reputation Notes

- **Standard OV certificates** build SmartScreen reputation gradually per publisher/binary across installs.
- **EV certificates / cloud HSM signing** provide higher initial trust and protect private keys in FIPS 140-2 Level 3 HSMs (keys never touch CI runners or developer laptops).
- **Consistent Publisher / Subject**: keep the certificate subject name stable across releases so reputation carries forward across upgrades alongside the locked WiX `UpgradeCode` GUIDs.

## Option 1: SignPath Foundation (Free for Open Source)

[SignPath Foundation](https://signpath.org/) provides free HSM-backed Authenticode signing for qualifying open-source projects with transparent release builds.

1. Apply for an OSS project account at `signpath.org` referencing `https://git.m4marvin.com/M4Marvin/omamic` and its `GPL-3.0-or-later` license.
2. Configure a signing policy in SignPath tied to Forgejo Actions (`.forgejo/workflows/release.yml`) workflow artifacts (approver review required before release promotion).
3. Add the Forgejo repository secrets:
   - `SIGNPATH_API_TOKEN`
   - `SIGNPATH_ORGANIZATION_ID`
   - `SIGNPATH_PROJECT_SLUG`
   - `SIGNPATH_SIGNING_POLICY_SLUG`
4. Submit `omamic.exe`, `omamicw.exe`, `omamic-x64.msi`, and `omamic-setup-x64.exe` from `.forgejo/workflows/release.yml` (via the SignPath API or `SIGNING_CERT_PFX` + `signtool.exe`).

## Option 2: Azure Artifact Signing (Trusted Signing)

[Azure Artifact Signing](https://learn.microsoft.com/en-us/azure/artifact-signing/) is Microsoft's managed HSM signing service with fast SmartScreen reputation integration and low monthly cost.

1. Create an Artifact Signing account and validate your identity/organization profile.
2. Create a Certificate Profile (`Public Trust`).
3. Configure Forgejo Actions repository secrets for Azure Artifact Signing (or OIDC federation where supported):
   - `AZURE_CLIENT_ID`
   - `AZURE_TENANT_ID`
   - `AZURE_SUBSCRIPTION_ID`
   - `AZURE_ARTIFACT_SIGNING_ENDPOINT`
   - `AZURE_ARTIFACT_SIGNING_ACCOUNT`
   - `AZURE_ARTIFACT_SIGNING_PROFILE`
4. Sign inside `.forgejo/workflows/release.yml` with `signtool.exe sign /dlib Azure.CodeSigning.Dlib.dll /fd SHA256 /tr http://timestamp.acs.microsoft.com /td SHA256`.

## Forgejo Actions Secret Hooks

Release workflows in `.forgejo/workflows/release.yml` pass signing secrets through `env:` so PR/unsigned builds skip signing cleanly while tagged production releases sign automatically when configured:

```yaml
- name: Sign Windows binaries (if configured)
  env:
    SIGNPATH_API_TOKEN: ${{ secrets.SIGNPATH_API_TOKEN }}
    SIGNING_CERT_PFX: ${{ secrets.SIGNING_CERT_PFX }}
    SIGNING_CERT_PASSWORD: ${{ secrets.SIGNING_CERT_PASSWORD }}
  run: |
    if (-not $env:SIGNING_CERT_PFX -and -not $env:SIGNPATH_API_TOKEN) {
      Write-Host "No Windows signing secrets configured; skipping signing."
      exit 0
    }
    Write-Host "Dispatching Authenticode signing for omamic artifacts..."
    # Call signtool.exe, SignPath API, or Azure Artifact Signing step here.
```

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
