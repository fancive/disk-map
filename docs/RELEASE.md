# Release, Signing & Homebrew Setup

Pushing a `v*` tag triggers [.github/workflows/release.yml](../.github/workflows/release.yml) to build macOS `arm64` and `x64` packages, publish GitHub Release assets, and update `fancive/homebrew-tap`.

## 1. Enable Developer ID Signing & Apple Notarization

Without these secrets, releases still build and upload unsigned. Adding them enables Gatekeeper-trusted Developer ID signing and automatic Apple notarization.

1. In [Apple Developer Certificates](https://developer.apple.com/account/resources/certificates/list), create a **Developer ID Application** certificate, install it into Keychain Access, and export the certificate + private key as `developer-id.p12`.
2. In [App Store Connect → Users and Access → Integrations → App Store Connect API](https://appstoreconnect.apple.com/access/integrations/api), generate an API key (`.p8`) and note its **Key ID** and **Issuer ID**.
3. Upload the secrets to `fancive/disk-map`:

```bash
base64 -i developer-id.p12 | pbcopy
gh secret set APPLE_CERTIFICATE -R fancive/disk-map

gh secret set APPLE_CERTIFICATE_PASSWORD -R fancive/disk-map
gh secret set APPLE_SIGNING_IDENTITY -R fancive/disk-map  # e.g. Developer ID Application: Your Name (TEAMID)

gh secret set APPLE_API_KEY -R fancive/disk-map           # Key ID
gh secret set APPLE_API_ISSUER -R fancive/disk-map        # Issuer UUID
base64 -i AuthKey_XXXXXX.p8 | gh secret set APPLE_API_KEY_P8 -R fancive/disk-map
```

## 2. Enable Automatic Homebrew Tap Updates

Create a fine-grained GitHub PAT with `Contents: Read and write` access to `fancive/homebrew-tap`, then store it as:

```bash
gh secret set HOMEBREW_TAP_TOKEN -R fancive/disk-map
```

## 3. Cut a Release

```bash
# Bump version in Cargo.toml, package.json, src-tauri/tauri.conf.json
git tag -a v0.2.2 -m "Disk Map v0.2.2"
git push origin main --tags
```
