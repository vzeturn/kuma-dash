#!/usr/bin/env bash
# Builds the self-installing ISO: iso/build.sh <folder with the output of package.sh>
# Writes kuma-dash-<version>-amd64.iso and its parts list there. Names follow docs/RELEASE-NAMING.md.
# Run as root on Ubuntu 22.04+ (WSL works) with internet and: debootstrap squashfs-tools xorriso mtools dosfstools
# The ISO holds Ubuntu 24.04, nginx, Uptime Kuma and kuma-dash. Installing it needs no network.
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "Run as root" >&2; exit 1; }
dist=$(realpath "$1"); here=$(cd "$(dirname "$0")" && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/../Cargo.toml" | head -n 1)
name=kuma-dash; product="$name $version"; package=$dist/$name-$version-amd64.tar.gz; out=$dist/$name-$version-amd64.iso
mirror=${MIRROR:-http://archive.ubuntu.com/ubuntu}
work=$(mktemp -d /var/tmp/kd-iso.XXXXXX); fs=$work/fs; iso=$work/iso
unmount() { for m in dev/pts dev proc sys; do if mountpoint -q "$fs/$m"; then umount "$fs/$m"; fi; done; }
# --one-file-system: never follow a mount that could not be released.
cleanup() { unmount || true; rm -rf --one-file-system "${work:?}"; }
trap cleanup EXIT
mkdir -p "$fs" "$iso"/{.disk,boot/grub/i386-pc,live}

debootstrap --variant=minbase noble "$fs" "$mirror"
for m in proc sys dev dev/pts; do mount --bind "/$m" "$fs/$m"; done
cat > "$fs/etc/apt/sources.list" <<LIST
deb $mirror noble main universe
deb $mirror noble-updates main universe
deb $mirror noble-security main universe
LIST
printf '#!/bin/sh\nexit 101\n' > "$fs/usr/sbin/policy-rc.d"; chmod +x "$fs/usr/sbin/policy-rc.d" # start nothing while building
export DEBIAN_FRONTEND=noninteractive LC_ALL=C
in_fs() { chroot "$fs" "$@"; }
in_fs apt-get update -q
in_fs apt-get dist-upgrade -yq
in_fs apt-get install -yq --no-install-recommends linux-image-virtual initramfs-tools zstd systemd-sysv systemd-resolved systemd-timesyncd \
  dbus udev kmod sudo passwd login util-linux fdisk dosfstools e2fsprogs grub2-common grub-pc-bin grub-efi-amd64-bin grub-efi-amd64-signed shim-signed \
  iproute2 iputils-ping netbase nftables openssh-server openssl nginx-light curl less nano bash-completion ca-certificates tzdata logrotate \
  open-vm-tools qemu-guest-agent

# The two services, exactly as install.sh lays them down.
mkdir "$work/pkg"; tar xzf "$package" -C "$work/pkg"; pkg=$work/pkg/kuma-dash
(cd "$pkg" && sha256sum --quiet -c SHA256SUMS)
cp -r "$pkg/uptime-kuma" "$fs/opt/uptime-kuma"
chown -R 0:0 "$fs/opt/uptime-kuma"; chmod -R u=rwX,go=rX "$fs/opt/uptime-kuma"
install -m 755 "$pkg/kuma-dash" "$fs/usr/local/bin/kuma-dash"
install -m 644 "$pkg"/systemd/*.service "$here"/files/kd-install.{service,target} "$fs/etc/systemd/system/"
install -m 755 "$here/files/kd-install" "$here/files/kd-network" "$fs/usr/local/sbin/"
install -m 644 "$here/files/nginx.conf" "$fs/etc/nginx/sites-available/default"
install -m 755 "$here/files/nftables.conf" "$fs/etc/nftables.conf"
sed "s/@PRODUCT@/$product/" "$here/files/issue" > "$fs/etc/issue"
install -D -m 755 "$here/files/initramfs-boot" "$fs/etc/initramfs-tools/scripts/kdinstall"
install -D -m 755 "$here/files/initramfs-hook" "$fs/etc/initramfs-tools/hooks/kdinstall"
mkdir -p "$fs/usr/local/share/doc/kuma-dash"; cp -r "$pkg"/{README.md,THIRD-PARTY-NOTICES.txt,docs,templates} "$fs/usr/local/share/doc/kuma-dash/"
cat > "$fs/etc/systemd/network/50-dhcp.network" <<'NET'
[Match]
Name=en* eth*

[Network]
DHCP=yes
NET
in_fs systemctl enable -q systemd-networkd systemd-resolved systemd-timesyncd nftables nginx ssh uptime-kuma kuma-dash
in_fs systemctl mask -q systemd-networkd-wait-online.service # without DHCP it only delays the start
in_fs systemctl disable -q apt-daily.timer apt-daily-upgrade.timer
printf 'GRUB_DEFAULT=0\nGRUB_TIMEOUT=3\nGRUB_DISTRIBUTOR="%s"\nGRUB_CMDLINE_LINUX_DEFAULT="quiet"\n# Keeps the firmware screen mode; otherwise the console is unreadable on some UEFI VMs.\nGRUB_TERMINAL=console\n' "$product" > "$fs/etc/default/grub"
ln -sf "/usr/share/zoneinfo/${TIMEZONE:-Asia/Ho_Chi_Minh}" "$fs/etc/localtime"
echo LANG=C.UTF-8 > "$fs/etc/default/locale"
echo "$name" > "$fs/etc/hostname"
printf '127.0.0.1 localhost\n127.0.1.1 %s\n::1 localhost ip6-localhost\n' "$name" > "$fs/etc/hosts"

# Without these the installer finds no disk or network on that hypervisor.
for driver in vmxnet3 vmw_pvscsi mptspi e1000 e1000e hv_netvsc hv_storvsc virtio_net virtio_blk virtio_scsi ahci nvme; do
  in_fs modinfo -k "$(ls "$fs/lib/modules")" "$driver" > /dev/null || { echo "Driver $driver is missing in the image" >&2; exit 1; }
done

# Boot files: signed ones, so UEFI Secure Boot works.
in_fs update-initramfs -u -k all
cp -L "$fs"/boot/vmlinuz-* "$iso/live/vmlinuz"; cp -L "$fs"/boot/initrd.img-* "$iso/live/initrd"
echo "$product" > "$iso/.disk/info" # the signed boot loader looks for this file
sed "s/@PRODUCT@/$product/" "$here/files/grub.cfg" > "$iso/boot/grub/grub.cfg"
in_fs grub-mkimage -O i386-pc-eltorito -p /boot/grub -o /eltorito.img biosdisk iso9660 normal linux search search_fs_file configfile test echo
mv "$fs/eltorito.img" "$iso/boot/grub/i386-pc/"; cp "$fs"/usr/lib/grub/i386-pc/{*.mod,*.lst} "$iso/boot/grub/i386-pc/"
efi=$work/efi.img; mkfs.vfat -C -n KDEFI "$efi" 12288 >/dev/null; mmd -i "$efi" ::EFI ::EFI/BOOT
mcopy -i "$efi" "$(find "$fs/usr/lib/shim" -name 'shimx64.efi.signed*' ! -type l | sort | tail -n 1)" ::EFI/BOOT/BOOTX64.EFI
mcopy -i "$efi" "$fs/usr/lib/grub/x86_64-efi-signed/gcdx64.efi.signed" ::EFI/BOOT/grubx64.efi
mcopy -i "$efi" "$fs/usr/lib/shim/mmx64.efi" ::EFI/BOOT/mmx64.efi

"$here/../ci/target/debug/appliance-ci" list "$fs" "$name" "$version" "$dist/cargo.json" > "$dist/$name-$version-amd64.cdx.json"

# Nothing that must be unique per machine may be in the image.
in_fs apt-get clean
find "$fs/var/lib/apt/lists" "$fs/var/log" -type f -delete
rm -f "$fs"/etc/ssh/ssh_host_* "$fs/usr/sbin/policy-rc.d" "$fs/var/lib/dbus/machine-id" "$fs/var/lib/systemd/random-seed" "$fs"/etc/.resolv.conf.*
: > "$fs/etc/machine-id"
printf '# This machine has no internet. Point this at an internal Ubuntu mirror to get updates.\n# deb http://mirror.example/ubuntu noble main universe\n' > "$fs/etc/apt/sources.list"
ln -sf ../run/systemd/resolve/stub-resolv.conf "$fs/etc/resolv.conf"
unmount
mksquashfs "$fs" "$iso/live/system.squashfs" -comp xz -noappend -no-progress -quiet
(cd "$iso/live" && sha256sum system.squashfs > system.squashfs.sha256)

xorriso -as mkisofs -quiet -r -J -V "$name-$version" -o "$out" \
  --grub2-mbr "$fs/usr/lib/grub/i386-pc/boot_hybrid.img" -partition_offset 16 --mbr-force-bootable \
  -append_partition 2 0xef "$efi" -appended_part_as_gpt \
  -b boot/grub/i386-pc/eltorito.img -no-emul-boot -boot-load-size 4 -boot-info-table --grub2-boot-info \
  -eltorito-alt-boot -e --interval:appended_partition_2:all:: -no-emul-boot "$iso"
ls -l "$out"
