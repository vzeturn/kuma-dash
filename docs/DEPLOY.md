# Deployment without internet

## A. New VM from the ISO (recommended)
`kuma-dash-<version>-amd64.iso` from the [latest release](https://github.com/vzeturn/kuma-dash/releases/latest) installs everything on an empty VM: Ubuntu 24.04, nginx with HTTPS, Uptime Kuma and the dashboard.

1. **VM:** x86-64, 2 vCPU, 2 GB RAM, 20 GB disk or more, one network card in the monitoring VLAN. BIOS and UEFI both work.
   Hyper-V generation 2 with Secure Boot: choose the template "Microsoft UEFI Certificate Authority".
2. **Check the copy:** its SHA-256 must be the one in `SHA256SUMS` of the release.
   Windows: `Get-FileHash kuma-dash-*.iso`, Linux: `sha256sum -c --ignore-missing SHA256SUMS`
3. Attach the ISO and start. An empty single disk is used without a question; any other disk needs `ERASE` typed.
4. **Network:** enter the machine name, fixed IP with prefix, gateway, DNS and internal time server, then confirm.
   Leave the address empty for DHCP. Reserve the address with the network team first. The rest runs by itself.
5. **Write down the three passwords** on the last screen, remove the ISO, type `SAVED`. They are different on every
   machine. Without the Linux password nobody gets in; with it, the first two stand in `/etc/kuma-dash.env`.
6. Open `https://<address>`, sign in as `admin`, change the password under Settings, add devices under Devices & alerts.

After that:
- **Network or time server:** change them with `sudo kd-network`. Incident times depend on a correct clock.
- **Certificate:** the generated one is self-signed, so browsers warn. Replace `/etc/kuma-dash/tls.crt` and `tls.key`,
  then `sudo systemctl reload nginx`.
- **Firewall:** the VM accepts ping, 22, 80 and 443. It must be able to ping the devices.
- **Backup:** back up the whole VM, or save only settings and history to one file. Both hold readable credentials: protect
  the copies and keep them on another machine.

      file=/root/kuma-dash-$(date +%Y%m%d-%H%M%S).tgz
      sudo systemctl stop kuma-dash uptime-kuma
      sudo tar czf $file -C / etc/kuma-dash.env etc/kuma-dash var/lib/private/kuma-dash var/lib/private/uptime-kuma
      sudo systemctl start uptime-kuma kuma-dash
      sudo tar tzf $file > /dev/null && sudo ls -l $file

- **Restore** such a file, on this VM or a new one with the same or a later version. Put its name in the first line. If the file
  is missing, damaged or something else, nothing is changed. The web passwords are then those of the backup, the Linux password
  stays. The present data is not deleted but kept in a folder `before-...`, whose name the last line shows:

      file=/root/kuma-dash-YYYYMMDD-HHMMSS.tgz
      old=/var/lib/private/before-$(date +%s)
      sudo tar tzf $file etc/kuma-dash.env etc/kuma-dash var/lib/private/kuma-dash var/lib/private/uptime-kuma > /dev/null &&
      sudo mkdir -m 700 $old $old/etc &&
      sudo cp -a /etc/kuma-dash.env /etc/kuma-dash $old/etc/ &&
      sudo systemctl stop kuma-dash uptime-kuma &&
      sudo mv /var/lib/private/kuma-dash /var/lib/private/uptime-kuma $old/ &&
      sudo tar xzf $file -C / &&
      sudo systemctl start uptime-kuma kuma-dash &&
      sudo systemctl reload nginx
      sudo ls /var/lib/private

- **Undo a restore**, also one that stopped halfway, with the name of that folder in the first line. If the disk is full, delete
  the folder `undone-...` and run the last three lines again. After a power cut in the middle, one of the two folders may still be
  in its old place: the present data is then partly there and partly in `before-...`, move it back by hand:

      old=/var/lib/private/before-NUMBER
      now=/var/lib/private/undone-$(date +%s)
      sudo test -d $old/kuma-dash -a -d $old/uptime-kuma &&
      sudo systemctl stop kuma-dash uptime-kuma &&
      sudo mkdir -p $now /var/lib/private/kuma-dash /var/lib/private/uptime-kuma &&
      sudo mv /var/lib/private/kuma-dash /var/lib/private/uptime-kuma $now/ &&
      sudo mv $old/kuma-dash $old/uptime-kuma /var/lib/private/ &&
      sudo cp -a $old/etc/kuma-dash.env $old/etc/kuma-dash /etc/ &&
      sudo systemctl start uptime-kuma kuma-dash &&
      sudo systemctl reload nginx

- **Security updates:** there is no internet, so none arrive by themselves. Enter an internal Ubuntu mirror in
  `/etc/apt/sources.list`, or follow the patch process of your organisation.

## B. Existing Linux server
Ubuntu 22.04, Debian 11, RHEL 9 or later, x86-64. Copy `kuma-dash-<version>-amd64.tar.gz` and `SHA256SUMS`, then:

    sha256sum -c --ignore-missing SHA256SUMS &&
    tar xzf kuma-dash-VERSION-amd64.tar.gz &&
    sudo BIND=0.0.0.0:8080 bash kuma-dash/install.sh

This is plain HTTP on port 8080; put your own HTTPS proxy in front, or leave out `BIND=...` to listen locally only.

## Upgrade (A and B)
Take a VM snapshot first; restoring it is the way back. Then copy the new package to the server, for example with
`scp kuma-dash-<version>-amd64.tar.gz itadmin@<address>:`, and there:

    tar xzf kuma-dash-VERSION-amd64.tar.gz && sudo bash kuma-dash/install.sh

Settings, sign-ins and history are kept. Ubuntu itself is not updated by this, see "Security updates".

## What does not work without internet
Alerts through Teams or Telegram and tickets in ServiceNow leave the network. They need a firewall rule or proxy for the
server. E-mail through an internal SMTP server and webhooks to internal systems work.

## Problems
    systemctl status kuma-dash uptime-kuma nginx
    sudo journalctl -u kuma-dash -u uptime-kuma -n 50

## Building the files (on a machine with internet)
    cargo build --release                # or the program from CI
    ./package.sh target/release/kuma-dash dist
    sudo iso/build.sh dist               # Ubuntu 22.04+, WSL works

Contents come from the Ubuntu archive, the Uptime Kuma 2.5.13 release on GitHub and the npm registry. Node.js is the
`node-linux-x64` package from npm, which is not published by the Node.js project itself.
