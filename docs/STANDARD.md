# Infrastructure Monitoring Standard (IT team on site)

This is a template: adapt it before use.
Where your organisation already defines naming, severity or SLA rules, those apply.

## 1. Naming: BUILDING-ZONE-LOCATION-TYPE-NN
| Part | Rule | Example |
|---|---|---|
| BUILDING | Building code | B1, B2 |
| ZONE | OF = Office, SF = Shopfloor, SR = Server room | SF |
| LOCATION | Floor, room or line; no '-' | F2, LINE03, IDF1 |
| TYPE | FW, RTR, CORE, SW, AP, SRV, UPS, PRN, CAM, PC | AP |
| NN | Sequence, at least 2 digits | 01 |

## 2. Default severity
| Device | Office | Shopfloor / Server room |
|---|---|---|
| FW, RTR, CORE, SRV | P1 | P1 |
| SW, AP, UPS | P3 | P2 |
| PRN, PC | P4 | P2 |
| CAM | P4 | P3 |

Exceptions (safety cameras, line control workstations): set the `severity` tag.

## 3. Response / resolution targets (examples, 24x7)
P1 15 min / 4 h · P2 30 min / 8 h · P3 4 h / 24 h · P4 8 h / 72 h

## 4. Incident process
1. Kuma reports Down; the dashboard opens an incident.
2. The team on site selects Handle within the response target and records an owner.
3. P1, P2: raise an ITSM ticket at once and record its number. P3, P4: raise one if it does not recover.
4. Follow the runbook. Escalate to the second level if the cause is unclear at 50% of the resolution target.
5. P1, P2: write an incident report within 3 working days.

## 5. RACI
| Activity | Team on site | Second level |
|---|---|---|
| Add or change monitors, naming | R, A | I |
| First-line handling of local devices | R, A | C |
| Network and firewall configuration changes | C | R, A |
| SSO, server, security review | R | A |

## 6. OT / shopfloor
Monitoring production equipment (PLC, CNC, HMI) needs separate approval from the OT owner and the security team.
ICMP approval for IT devices does not automatically cover the OT network.

## 7. Review cycle
Weekly: open incidents and flapping devices. Monthly: report to the second level.
Quarterly: review inventory, access, severity and SLA targets.

## KPI definitions

All figures come from up/down state and ping latency. Maintenance, pending and unmonitored time are excluded.

| KPI | Definition |
|---|---|
| Availability | up time / (up time + down time) |
| Availability target (SLO) | `AVAILABILITY_TARGET`, default 99.5 %. Confirm the value with the service owner |
| Devices meeting target | devices with availability at or above the target / devices with data |
| Error budget used | down time / ((1 - target) x measured time) |
| Outage | one continuous down period of one device |
| Mean time between failures | total up time / number of outages |
| Mean time to recover | total down time / number of outages |
| Unstable device | 3 or more outages in the selected period |
| Latency | average and peak of the ping checks; a trend indicator, not a packet-loss or bandwidth measure |
| Previous period | the period of equal length immediately before the selected one |

CPU, memory, disk and traffic are not shown: ping cannot measure them.
