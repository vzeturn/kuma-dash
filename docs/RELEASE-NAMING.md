# Names and versions of releases

One pattern for every appliance (kuma-dash, grc-dashboard, sr-vault and later ones).

| What | Rule | Example |
|---|---|---|
| Name | The name of the repository: lower case, hyphens | `kuma-dash` |
| Version | `X.YYMM.Z`: X changes when an update needs manual steps, YYMM is year and month, Z counts within the month | `1.2612.0` |
| Tag | `v<version>`, on the main branch | `v1.2612.0` |
| Release title | `<Product> <version>` | Kuma Dash 1.2612.0 |
| ISO | `<name>-<version>-amd64.iso` | `kuma-dash-1.2612.0-amd64.iso` |
| Other packages | `<name>-<version>-amd64.<ext>` | `kuma-dash-1.2612.0-amd64.tar.gz` |
| Parts list (CycloneDX) | `<name>-<version>-amd64.cdx.json` | `kuma-dash-1.2612.0-amd64.cdx.json` |
| Checksums | `SHA256SUMS`; `SHA256SUMS.sig` when the repository has a signing key | |

- No further words in file names: no product title, no date, no "Installer", no "x64".
- ISO volume label, boot menu, console and web page show `<name> <version>` (the label with a hyphen). The suggested host name
  is the name.
- The version stands in `Cargo.toml` and nowhere else; the build takes it from there and the release stops if the tag differs.
- A published release is never changed; GitHub refuses it (immutable releases, protected tags). A repair is a new version, also
  when the last job of the release, which downloads and installs the published ISO, fails.
- Folders with data, accounts and services keep the names they were installed with, so that an update never moves data.
