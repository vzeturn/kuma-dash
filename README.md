# kuma-dash

Dashboard, incident and SLA layer on top of Uptime Kuma. Kuma still does the pinging and alerting.

> New work goes into [SR Ops Center](https://github.com/vzeturn/sr-ops-center): devices, incidents and risks in one program for
> Windows Server, with its own checks and alerts. It can take over the data of this dashboard.

## Download and install
**[Download the latest release](https://github.com/vzeturn/kuma-dash/releases/latest)**: take
`kuma-dash-<version>-amd64.iso` and `SHA256SUMS`. The server needs **no internet**.

1. **Check the file.** Windows: `Get-FileHash kuma-dash-*.iso` must show the value in `SHA256SUMS`.
   Linux: `sha256sum -c --ignore-missing SHA256SUMS`
2. **Make a VM:** x86-64, 2 CPU, 2 GB memory, 20 GB disk, BIOS or UEFI. Start it from the ISO and answer the questions about
   the network. The ISO installs Ubuntu, the HTTPS web server, Uptime Kuma and the dashboard.
3. **First sign-in:** write down the three passwords on the last screen, they are different on every machine. Open
   `https://<address>`, accept the warning about the certificate, sign in as `admin` and change the password under Settings.
4. **Update an existing VM, data stays:** take a snapshot, copy `kuma-dash-<version>-amd64.tar.gz` to the VM, then
   `tar xzf kuma-dash-VERSION-amd64.tar.gz && sudo bash kuma-dash/install.sh`

Details, backup and restore: [docs/DEPLOY.md](docs/DEPLOY.md). How files and versions are named:
[docs/RELEASE-NAMING.md](docs/RELEASE-NAMING.md).

- **Existing Linux server:** unpack the `tar.gz` and run `sudo bash kuma-dash/install.sh`.
- With internet and the GitHub CLI:

      bash <(gh api repos/vzeturn/kuma-dash/contents/install.sh -H "Accept: application/vnd.github.raw")

| Optional variable for install.sh | Effect |
|---|---|
| `BIND=0.0.0.0:8080` | Reachable from other machines over plain HTTP |
| `KUMA_URL`, `KUMA_USER`, `KUMA_PASSWORD` | Use an existing Uptime Kuma. The account must not use two-factor sign-in |
| `KUMA_API_KEY` | Needed only if API keys are in use there. A key without an account shows devices but cannot manage them |
| `UNINSTALL=1` | Remove the programs; settings and history are kept |

Settings: `/etc/kuma-dash.env`. History: `/var/lib/kuma-dash` and `/var/lib/uptime-kuma`.
Restart after editing settings: `sudo systemctl restart kuma-dash`.

**Windows** (`install.ps1`) downloads Uptime Kuma during the install, so it needs internet. Every release is installed, updated and removed once on Windows Server by the build.

## Devices & alerts
| | Operator | Admin |
|---|---|---|
| Pause, resume, schedule maintenance | yes | yes |
| Add, edit, delete, import devices | | yes |
| Alert channels: e-mail, Teams, Telegram, webhook | | yes |

- CSV import uses the columns `device_name` and `ip` (see `templates/device-inventory.csv`), and optionally `check`
  (ping, port, http), `port`, `interval`, `retries`. Names that already exist are skipped.
- Every change is written to the audit log, without alert passwords or addresses.
- This uses Uptime Kuma's internal interface, which is not a documented API. Tested with 2.5.13, the version installed here.
- Not here, still in Uptime Kuma: status pages, proxies, tags, recurring maintenance and other check types.

## Settings page (admin)
Organisation, logo, time zone, availability target, SLA, users, ServiceNow (with a connection test) and cabling are edited
under **Settings** and take effect at once. They are stored in the database and win over the settings file.

- User passwords are stored hashed (PBKDF2). ServiceNow and Uptime Kuma credentials must be usable by the program, so
  they are stored readable: protect the history folder and its backups.
- Change the generated `admin` password after the first sign-in: until then it is also readable in the settings file.
- Nobody can sign in any more? Put `RESET_SETTINGS=1` in the settings file, restart, take it out again. This removes
  everything saved on the Settings page; `DASH_USERS` from the file applies again.
- Only in the settings file: Uptime Kuma address and account, `BIND`, `POLL_SECONDS`, single sign-on.

## Names and tags
- Name monitors `BUILDING-ZONE-LOCATION-TYPE-NN`, e.g. `B1-SF-LINE03-AP-01` (see `docs/STANDARD.md`).
- Tags `building`, `zone`, `location`, `device`, `severity` override what is read from the name.
  New tags may need a Kuma restart. Tag values keep only unaccented letters, digits and `_`.

## TV mode
Open `/?tv=1&seconds=20&hours=24` (hours: 1, 24 or 168), or select **TV mode**.
Screens rotate: Operations overview, one screen per building, Availability & performance, Reliability KPIs,
Incidents & SLA. A new root cause jumps back to the overview. Keys: ← → change screen, Space pause, T time range, Esc exit. Sign in the TV with a `viewer` account.
Designed for 16:9 at 1920×1080.

## Network map
The first screen is a topology tree banded by Building and Zone. A down device whose uplink is healthy is shown as
the likely root cause; down devices behind it are grouped under it.
Set `TOPOLOGY_FILE` to a CSV of `device_name,uplink_name` (see `templates/topology.csv`) with your real cabling.
Devices not listed get an inferred uplink (same-location switch, then building switch, then core), which may be wrong.
It is a logical tree with one uplink per device: redundant paths and floor plans are not modelled.

## ServiceNow (optional)
Set the variables in `templates/servicenow.env.example`. Operators can create a ticket, add work notes and resolve it
from the incident dialog; state and assignee sync back every 30 s. Automatic creation is off unless
`SNOW_AUTO_SEVERITIES` is set, and devices behind a failed uplink get no automatic ticket of their own.

Ask the ServiceNow team for: a sub-production instance first, an integration account or OAuth client allowed to create, read and
update incidents, and the correct assignment group, caller and close code. Mandatory fields and business rules differ
between instances, so test there before production.

## Build from source
    cargo build --release
    KUMA_USER=xxx KUMA_PASSWORD=xxx DASH_USERS="alex:ChangeThisPassword:admin" ./target/release/kuma-dash

PowerShell: `$env:KUMA_USER="xxx"; $env:KUMA_PASSWORD="xxx"; $env:DASH_USERS="..."; .\target\release\kuma-dash.exe`
Open http://127.0.0.1:8080. Without DASH_USERS it is read-only and loopback only.

## Production: Entra ID SSO through a reverse proxy (HTTPS)
    AUTH_MODE=proxy
    PROXY_SECRET=<random string, 24+ characters>
    USER_HEADER=x-forwarded-email
    OPERATORS=a@company.com,b@company.com
    ADMINS=c@company.com

The proxy (for example oauth2-proxy with Nginx, or an SSO proxy you already have) must:
1. Authenticate against Entra ID. The identity team usually provides the app registration.
2. **Overwrite** `X-Forwarded-Email` and `X-Proxy-Secret` on every request.
3. Terminate HTTPS. Keep the dashboard on 127.0.0.1.

## Settings
| Variable | Default |
|---|---|
| KUMA_URL | http://127.0.0.1:3001 |
| BIND | 127.0.0.1:8080 |
| POLL_SECONDS | 15 |
| DB_PATH | kuma-dash.db |
| TZ_OFFSET_HOURS | 7 |
| ORG_NAME | IT Operations |
| TOPOLOGY_FILE | none; CSV of real uplinks |
| BRAND_LOGO | none; path to your .svg/.png logo |
| SLA (`sev:response min:resolution min`) | P1:15:240,P2:30:480,P3:240:1440,P4:480:4320 |

The default SLA targets are **examples** to agree with your organisation.

## How figures are calculated
- An incident opens when Kuma reports Down and closes on Up or Maintenance. Acknowledgement is the first save while it is open.
- Availability = up / (up + down). Maintenance, pending and unmonitored time are excluded (see Coverage).
- SLA clocks run 24x7; business hours are not supported.

## Limits
- ServiceNow support uses the standard `incident` table and was tested against a mock only.
- Latency and down-count history is kept for 8 days.
- The audit log rejects edits and deletes in the database, but anyone with write access to the file can bypass that.
  Restrict file permissions and back it up.
- Logo: not included. Set BRAND_LOGO, or use the Settings page. Use a version made for dark backgrounds.
- Roboto is bundled; licence in `static/fonts/LICENSE`.
- A version 0.1 database cannot be reused: change DB_PATH or delete the old file.

## Documents and templates
- `docs/STANDARD.md`: naming, severity, incident process, RACI.
- `templates/`: device inventory, approval request, incident report, monthly report.

## Visual design
- Palette colours, 50%/25% tints and white only; a test fails on anything else.
- There is no red: Down is orange, always with a shape and a text label.
- Roboto; uppercase bold headlines; no italics, shadows or gradients.
- Normal states stay neutral so that problems stand out.

`AVAILABILITY_TARGET` (default `99.5`) sets the objective used by the reliability KPIs. See `docs/STANDARD.md` for definitions.
Latency and trend samples are kept for 8 days; up/down events are kept without limit.
