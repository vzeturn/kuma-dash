#!/usr/bin/env bash
# Installs or upgrades Uptime Kuma and kuma-dash as systemd services. See docs/DEPLOY.md.
# From the unpacked package it needs no internet. On its own it downloads the package with the GitHub CLI.
set -euo pipefail
REPO=vzeturn/kuma-dash
CONF=/etc/kuma-dash.env
BIN=/usr/local/bin/kuma-dash
KUMA=/opt/uptime-kuma
UNITS=/etc/systemd/system

die() { echo "ERROR: $*" >&2; exit 1; }
root() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }
ask() { local v; read -r -p "$1" v </dev/tty || die "Set $2 for an unattended install"; echo "$v"; }
ask_secret() { local v; read -r -s -p "$1" v </dev/tty || die "Set $2 for an unattended install"; echo >/dev/tty; echo "$v"; }
random() { head -c 256 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 20; }
# True when something listens on this local port.
listening() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }

command -v systemctl >/dev/null || die "systemd is required"

if [ "${UNINSTALL:-}" = 1 ]; then
  root systemctl disable --now kuma-dash uptime-kuma 2>/dev/null || true
  root rm -rf "$UNITS/kuma-dash.service" "$UNITS/uptime-kuma.service" "$BIN" "$KUMA"
  root systemctl daemon-reload
  echo "Removed. Kept: settings in $CONF, history in /var/lib/kuma-dash and /var/lib/uptime-kuma"
  exit 0
fi

# Check the machine before changing anything.
[ "$(uname -m)" = x86_64 ] || die "This package is for x86-64 machines only"
version=$(systemctl --version | sed -n '1s/^systemd \([0-9]*\).*/\1/p')
[ "${version:-0}" -ge 247 ] || die "systemd 247 or later is required (Ubuntu 22.04, Debian 11, RHEL 9 or later); this is ${version:-unknown}"
[ "$(id -u)" = 0 ] || command -v sudo >/dev/null || die "Run this as root"

tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
src=$(cd "$(dirname "${BASH_SOURCE[0]}")" 2>/dev/null && pwd || true)
if [ -z "$src" ] || [ ! -f "$src/SHA256SUMS" ]; then
  command -v gh >/dev/null || die "Run install.sh from the unpacked package, or install the GitHub CLI and run 'gh auth login'"
  gh release download -R "$REPO" -p 'kuma-dash-*-amd64.tar.gz' -D "$tmp"
  tar -xzf "$tmp"/kuma-dash-*-amd64.tar.gz -C "$tmp"
  src=$tmp/kuma-dash
fi
echo "Checking the package..."
(cd "$src" && sha256sum --quiet -c SHA256SUMS) || die "The package is damaged or incomplete; copy it again"

created=
if ! root test -f "$CONF"; then
  url=${KUMA_URL:-}; user=${KUMA_USER:-}; password=${KUMA_PASSWORD:-}; key=${KUMA_API_KEY:-}
  if [ -z "$url" ]; then
    url=http://127.0.0.1:3001
    if listening 3001; then
      echo "Found something at $url; using it as the existing Uptime Kuma."
    else
      user=kuma-dash; password=$(random)
    fi
  fi
  # An existing Kuma: its account lets the dashboard manage devices, a key alone only shows them.
  if [ -z "$user$key" ]; then
    user=$(ask "Uptime Kuma user name: " KUMA_USER)
    password=$(ask_secret "Uptime Kuma password: " KUMA_PASSWORD)
    key=$(ask "API key (only if API keys are in use there, otherwise press Enter): " KUMA_API_KEY)
  fi
  bind=${BIND:-127.0.0.1:8080}
  listening "${bind##*:}" && die "Port ${bind##*:} is already in use; choose another, for example BIND=127.0.0.1:8090"
  admin=$(random); tv=$(random)
  (umask 077; cat > "$tmp/env" <<CONFIG
KUMA_URL=$url
KUMA_USER=$user
KUMA_PASSWORD=$password
KUMA_API_KEY=$key
BIND=$bind
DASH_USERS=admin:$admin:admin,tv:$tv:viewer
# More settings: see README.md
CONFIG
  )
  root install -m 600 -o root -g root "$tmp/env" "$CONF"
  created=1
fi

# "kuma-dash" is the account of the Uptime Kuma that this script installs.
if root grep -qx 'KUMA_USER=kuma-dash' "$CONF"; then
  command -v ping >/dev/null || die "The 'ping' program is missing. Install iputils-ping (Debian, Ubuntu) or iputils (RHEL) from the installation media, then run this again"
  if [ "$(cat "$KUMA/VERSION" 2>/dev/null)" != "$(cat "$src/uptime-kuma/VERSION")" ] || ! root test -f "$UNITS/uptime-kuma.service"; then
    echo "Installing Uptime Kuma $(cat "$src/uptime-kuma/VERSION")..."
    root systemctl stop uptime-kuma 2>/dev/null || true
    root rm -rf "$KUMA.new"
    root cp -r "$src/uptime-kuma" "$KUMA.new"
    root chown -R root:root "$KUMA.new"
    root chmod -R u=rwX,go=rX "$KUMA.new"
    root rm -rf "$KUMA"
    root mv "$KUMA.new" "$KUMA"
  fi
  root install -m 644 "$src/systemd/uptime-kuma.service" "$UNITS/uptime-kuma.service"
  local_kuma=uptime-kuma
fi

root install -m 755 "$src/kuma-dash" "$BIN"
# The console of a VM made from the ISO names the installed version.
root sed -i "1s/^\(kuma-dash .*\|IT Monitoring\)$/kuma-dash $(cat "$src/VERSION")/" /etc/issue 2>/dev/null || true
root install -m 644 "$src/systemd/kuma-dash.service" "$UNITS/kuma-dash.service"
if command -v restorecon >/dev/null; then # SELinux labels
  root restorecon -R "$BIN" "$UNITS/kuma-dash.service" "$CONF"
  if [ -n "${local_kuma:-}" ]; then root restorecon -R "$KUMA" "$UNITS/uptime-kuma.service"; fi
fi
root systemctl daemon-reload
root systemctl enable -q ${local_kuma:-} kuma-dash
root systemctl restart ${local_kuma:-} kuma-dash

bind=$(root sed -n 's/^BIND=//p' "$CONF" | tail -n1); bind=${bind:-127.0.0.1:8080}; port=${bind##*:}
for _ in $(seq 15); do sleep 1; listening "$port" && break; done
if ! listening "$port"; then
  root journalctl -u kuma-dash -n 20 --no-pager >&2
  die "The dashboard did not start; see the log above"
fi
# The dashboard logs this once Uptime Kuma answers and its account works.
if [ -n "${local_kuma:-}" ]; then
  echo "Waiting for Uptime Kuma (the first start takes up to a minute)..."
  since=$(root systemctl show -p ActiveEnterTimestamp --value kuma-dash)
  for _ in $(seq 90); do
    root journalctl -u kuma-dash --since "$since" --no-pager 2>/dev/null | grep -q 'Uptime Kuma is connected' && { ready=1; break; }
    sleep 2
  done
  [ -n "${ready:-}" ] || echo "WARNING: no connection to Uptime Kuma yet. See: journalctl -u uptime-kuma -u kuma-dash" >&2
fi

address=127.0.0.1
case $bind in 127.*|'[::1]'*) ;; *) address=$(hostname -I 2>/dev/null | awk '{print $1}'); address=${address:-127.0.0.1} ;; esac
echo
echo "Dashboard: http://$address:$port   TV: http://$address:$port/?tv=1"
if [ -n "$created" ]; then
  echo "Sign in:   admin / $admin"
  echo "TV:        tv / $tv"
  echo "Both are stored in $CONF"
  echo "Next: sign in, change the password under Settings, then add devices under \"Devices & alerts\"."
else
  echo "Upgraded. Settings and sign-ins were kept"
fi
if [ "$address" != 127.0.0.1 ]; then
  if command -v firewall-cmd >/dev/null && root firewall-cmd --state >/dev/null 2>&1; then
    echo "Firewall: root firewall-cmd --permanent --add-port=$port/tcp && root firewall-cmd --reload" | sed 's/root /sudo /g'
  elif command -v ufw >/dev/null && root ufw status 2>/dev/null | grep -q '^Status: active'; then
    echo "Firewall: sudo ufw allow $port/tcp"
  fi
fi
