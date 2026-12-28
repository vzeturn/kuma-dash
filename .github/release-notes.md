Dashboard, incidents and SLA on top of Uptime Kuma, as a virtual machine that needs no internet.

## Install
1. Download `kuma-dash-@VERSION@-amd64.iso` and `SHA256SUMS` and compare the checksum (Windows: `Get-FileHash`, Linux: `sha256sum -c --ignore-missing SHA256SUMS`).
2. Start a new VM from it: x86-64, 2 CPU, 2 GB memory, 20 GB disk, BIOS or UEFI. Answer the questions about the network.
3. Write down the three passwords on the last screen, then open `https://<address>` and sign in as `admin`.

Update of an existing VM, data stays: copy `kuma-dash-@VERSION@-amd64.tar.gz` to it, unpack, `sudo bash kuma-dash/install.sh`. Backup, restore and everything else: [docs/DEPLOY.md](https://github.com/vzeturn/kuma-dash/blob/v@VERSION@/docs/DEPLOY.md).

| File | For |
|---|---|
| `kuma-dash-@VERSION@-amd64.iso` | New VM |
| `kuma-dash-@VERSION@-amd64.tar.gz` | Update, or an existing Linux server |
| `kuma-dash-@VERSION@-amd64.zip` | Windows Server; the installation downloads Uptime Kuma and needs internet |
| `kuma-dash-@VERSION@-amd64.cdx.json` | Everything inside the ISO, with version, licence and source |

## Tested before publishing
Exactly this ISO, in virtual machines without internet, on BIOS (virtio) and on UEFI with Secure Boot (the virtual disk and network card of VMware, under QEMU): installation, first sign-in at the console and the web page, new password, a monitored device, backup, restore, update, restart. Not tested: ESXi and Hyper-V themselves, real hardware, the update from an older version (this is the first release; the update was run onto the same version), a restore on another VM.

## Known limits
- **Updates of Ubuntu do not arrive by themselves**, because the machine has no internet. Name an internal mirror in `/etc/apt/sources.list`, or install a later ISO on a new VM and restore the backup.
- The certificate is made by the machine itself, so browsers warn until you replace it.
- Alerts through Teams or Telegram and tickets in ServiceNow need a way out of the network.
- The files have checksums and a GitHub attestation of their origin (`gh attestation verify <file> -R vzeturn/kuma-dash`), but no signature of their own: there is no signing key for this repository.
- Not an official product of Ubuntu or Uptime Kuma.

## Licences
The ISO contains unchanged packages of Ubuntu 24.04, [Uptime Kuma](https://github.com/louislam/uptime-kuma) (MIT) and Node.js. Licence texts are on the machine in `/usr/share/doc/*/copyright`, `/opt/uptime-kuma` and `/usr/local/share/doc/kuma-dash/THIRD-PARTY-NOTICES.txt`. The parts list links the source code of every Ubuntu package in exactly the version used; with a package name you also get it with `apt-get source`.
