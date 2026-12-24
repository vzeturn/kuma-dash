# Deployment without internet

## A. New VM from the ISO (recommended)
`it-monitoring.iso` installs everything on an empty VM: Ubuntu 24.04, nginx with HTTPS, Uptime Kuma and the dashboard.

1. **VM:** x86-64, 2 vCPU, 2 GB RAM, 20 GB disk or more, one network card in the monitoring VLAN. BIOS and UEFI both work.
   Hyper-V generation 2 with Secure Boot: choose the template "Microsoft UEFI Certificate Authority".
2. **Check the copy:** the SHA-256 must match the `.sha256` file. PowerShell: `Get-FileHash it-monitoring.iso`
3. Attach the ISO and start. An empty single disk is used without a question; any other disk needs `ERASE` typed.
4. **Network:** enter the machine name, fixed IP with prefix, gateway, DNS and internal time server, then confirm.
   Leave the address empty for DHCP. Reserve the address with the network team first. The rest runs by itself.
5. **Write down the three passwords** on the last screen, remove the ISO, press Enter.
6. Open `https://<address>`, sign in as `admin`, change the password under Settings, add devices under Devices & alerts.

After that:
- **Network or time server:** change them with `sudo kd-network`. Incident times depend on a correct clock.
- **Certificate:** the generated one is self-signed, so browsers warn. Replace `/etc/kuma-dash/tls.crt` and `tls.key`,
  then `sudo systemctl reload nginx`.
- **Firewall:** the VM accepts ping, 22, 80 and 443. It must be able to ping the devices.
- **Backup:** back up the whole VM. It holds the history and readable credentials, so protect the copies.
- **Security updates:** there is no internet, so none arrive by themselves. Enter an internal Ubuntu mirror in
  `/etc/apt/sources.list`, or follow the patch process of your organisation.

## B. Existing Linux server
Ubuntu 22.04, Debian 11, RHEL 9 or later, x86-64. Copy `kuma-dash-linux-x64.tar.gz`, then:

    sha256sum kuma-dash-linux-x64.tar.gz        # compare with the .sha256 file
    tar xzf kuma-dash-linux-x64.tar.gz
    sudo BIND=0.0.0.0:8080 bash kuma-dash/install.sh

This is plain HTTP on port 8080; put your own HTTPS proxy in front, or leave out `BIND=...` to listen locally only.

## Upgrade (A and B)
Copy the new `kuma-dash-linux-x64.tar.gz` to the server, unpack it and run `sudo bash kuma-dash/install.sh`.
Settings, sign-ins and history are kept. Take a VM snapshot first; restoring it is the way back.

## What does not work without internet
Alerts through Teams or Telegram and tickets in ServiceNow leave the network. They need a firewall rule or proxy for the
server. E-mail through an internal SMTP server and webhooks to internal systems work.

## Problems
    systemctl status kuma-dash uptime-kuma nginx
    sudo journalctl -u kuma-dash -u uptime-kuma -n 50

## Building the files (on a machine with internet)
    cargo build --release                # or the program from CI
    ./package.sh target/release/kuma-dash dist/kuma-dash-linux-x64.tar.gz
    sudo iso/build.sh dist/kuma-dash-linux-x64.tar.gz dist/it-monitoring.iso     # Ubuntu 22.04+, WSL works

Contents come from the Ubuntu archive, the Uptime Kuma 2.5.13 release on GitHub and the npm registry. Node.js is the
`node-linux-x64` package from npm, which is not published by the Node.js project itself.
