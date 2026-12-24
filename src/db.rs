//! Status history, incidents, audit log and SLA reporting.
use crate::metrics::Monitor;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::BTreeMap;

/// The dashboard was not collecting data.
pub const UNKNOWN: u8 = 255;

pub type Res<T> = rusqlite::Result<T>;

/// (response minutes, resolution minutes) per severity.
pub type Sla = BTreeMap<String, (i64, i64)>;

pub fn open(path: &str) -> Res<Connection> {
    let c = Connection::open(path)?;
    c.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS events(
           id INTEGER PRIMARY KEY, monitor_id TEXT NOT NULL, name TEXT NOT NULL,
           area TEXT NOT NULL, status INTEGER NOT NULL, ts INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS idx_events ON events(monitor_id, id);
         CREATE TABLE IF NOT EXISTS incidents(
           id INTEGER PRIMARY KEY, monitor_id TEXT NOT NULL, name TEXT NOT NULL,
           area TEXT NOT NULL, severity TEXT NOT NULL, started INTEGER NOT NULL,
           acked INTEGER, acked_by TEXT, owner TEXT NOT NULL DEFAULT '',
           ticket TEXT NOT NULL DEFAULT '', note TEXT NOT NULL DEFAULT '',
           resolved INTEGER, estimated INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS audit(
           id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, user TEXT NOT NULL,
           action TEXT NOT NULL, detail TEXT NOT NULL);
         CREATE TRIGGER IF NOT EXISTS audit_no_update BEFORE UPDATE ON audit
           BEGIN SELECT RAISE(ABORT,'audit log is append-only'); END;
         CREATE TRIGGER IF NOT EXISTS audit_no_delete BEFORE DELETE ON audit
           BEGIN SELECT RAISE(ABORT,'audit log is append-only'); END;
         CREATE TABLE IF NOT EXISTS snow(
           incident_id INTEGER PRIMARY KEY, sys_id TEXT NOT NULL, number TEXT NOT NULL,
           state TEXT NOT NULL DEFAULT '', assignee TEXT NOT NULL DEFAULT '',
           recovery_sent INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS samples(ts INTEGER NOT NULL, zone TEXT NOT NULL, down INTEGER NOT NULL, ping REAL);
         CREATE INDEX IF NOT EXISTS idx_samples ON samples(ts);
         CREATE TABLE IF NOT EXISTS latency(id TEXT NOT NULL, b INTEGER NOT NULL, n INTEGER NOT NULL,
           total REAL NOT NULL, peak REAL NOT NULL, PRIMARY KEY(id,b));
         CREATE TABLE IF NOT EXISTS settings(k TEXT PRIMARY KEY, v TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v INTEGER NOT NULL);",
    )?;
    Ok(c)
}

fn last_event(c: &Connection, id: &str) -> Res<Option<(u8, i64)>> {
    c.query_row(
        "SELECT status,ts FROM events WHERE monitor_id=?1 ORDER BY id DESC LIMIT 1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

fn add_event(c: &Connection, id: &str, name: &str, area: &str, status: u8, ts: i64) -> Res<()> {
    c.execute(
        "INSERT INTO events(monitor_id,name,area,status,ts) VALUES(?1,?2,?3,?4,?5)",
        params![id, name, area, status, ts],
    )?;
    Ok(())
}

pub fn since(c: &Connection, id: &str) -> Res<Option<i64>> {
    Ok(last_event(c, id)?.map(|e| e.1))
}

/// Store one poll. A longer silence than `max_gap` counts as lost monitoring.
pub fn record(c: &mut Connection, monitors: &[Monitor], now: i64, max_gap: i64) -> Res<()> {
    let tx = c.transaction()?;
    let last_poll: Option<i64> = tx
        .query_row("SELECT v FROM meta WHERE k='last_poll'", [], |r| r.get(0))
        .optional()?;
    // Devices currently tracked (last event is not UNKNOWN).
    let known: Vec<(String, String, String)> = tx
        .prepare(
            "SELECT monitor_id,name,area FROM events WHERE id IN
             (SELECT MAX(id) FROM events GROUP BY monitor_id) AND status<>255",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Res<_>>()?;
    let gap = last_poll.filter(|t| now - t > max_gap);
    for (id, name, area) in &known {
        let removed = !monitors.iter().any(|m| &m.id == id);
        if let Some(t) = gap {
            add_event(&tx, id, name, area, UNKNOWN, t)?;
            tx.execute("UPDATE incidents SET estimated=1 WHERE monitor_id=?1 AND resolved IS NULL", [id])?;
        } else if removed {
            add_event(&tx, id, name, area, UNKNOWN, now)?;
        }
        if removed {
            tx.execute(
                "UPDATE incidents SET resolved=?2, estimated=1 WHERE monitor_id=?1 AND resolved IS NULL",
                params![id, now],
            )?;
        }
    }
    for m in monitors {
        if last_event(&tx, &m.id)?.map(|e| e.0) != Some(m.status) {
            add_event(&tx, &m.id, &m.name, &m.area, m.status, now)?;
        }
        match m.status {
            0 => {
                tx.execute(
                    "INSERT INTO incidents(monitor_id,name,area,severity,started)
                     SELECT ?1,?2,?3,?4,?5 WHERE NOT EXISTS
                     (SELECT 1 FROM incidents WHERE monitor_id=?1 AND resolved IS NULL)",
                    params![m.id, m.name, m.area, m.severity, now],
                )?;
            }
            1 | 3 => {
                tx.execute(
                    "UPDATE incidents SET resolved=?2 WHERE monitor_id=?1 AND resolved IS NULL",
                    params![m.id, now],
                )?;
            }
            _ => {}
        }
    }
    let mut zones: BTreeMap<&str, (i64, f64, i64)> = BTreeMap::new();
    for m in monitors {
        let z = zones.entry(m.zone.as_str()).or_default();
        z.0 += i64::from(m.status == 0);
        if let (1, Some(ping)) = (m.status, m.ping_ms) {
            z.1 += ping;
            z.2 += 1;
        }
    }
    for (zone, (down, sum, n)) in zones {
        let ping = (n > 0).then(|| sum / n as f64);
        tx.execute("INSERT INTO samples VALUES(?1,?2,?3,?4)", params![now, zone, down, ping])?;
    }
    tx.execute("DELETE FROM samples WHERE ts<?1", [now - 8 * 86400])?;
    // Per-device latency is kept in 5-minute buckets to bound the database size.
    for m in monitors {
        if let (1, Some(ms)) = (m.status, m.ping_ms) {
            tx.execute(
                "INSERT INTO latency VALUES(?1,?2,1,?3,?3) ON CONFLICT(id,b) DO UPDATE SET n=n+1, total=total+?3, peak=MAX(peak,?3)",
                params![m.id, now / 300 * 300, ms],
            )?;
        }
    }
    tx.execute("DELETE FROM latency WHERE b<?1", [now - 8 * 86400])?;
    tx.execute("INSERT OR REPLACE INTO meta(k,v) VALUES('last_poll',?1)", [now])?;
    tx.commit()
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Incident {
    pub id: i64,
    pub monitor_id: String,
    pub name: String,
    pub area: String,
    pub severity: String,
    pub started: i64,
    pub acked: Option<i64>,
    pub acked_by: Option<String>,
    pub owner: String,
    pub ticket: String,
    pub note: String,
    pub resolved: Option<i64>,
    pub estimated: bool,
    pub ack_breached: bool,
    pub resolve_breached: bool,
}

fn incident(r: &Row, sla: &Sla, now: i64) -> Res<Incident> {
    let severity: String = r.get("severity")?;
    let (ack_min, fix_min) = sla.get(&severity).copied().unwrap_or((240, 1440));
    let started: i64 = r.get("started")?;
    let acked: Option<i64> = r.get("acked")?;
    let resolved: Option<i64> = r.get("resolved")?;
    Ok(Incident {
        id: r.get("id")?,
        monitor_id: r.get("monitor_id")?,
        name: r.get("name")?,
        area: r.get("area")?,
        ack_breached: acked.or(resolved).unwrap_or(now) - started > ack_min * 60,
        resolve_breached: resolved.unwrap_or(now) - started > fix_min * 60,
        severity,
        started,
        acked,
        acked_by: r.get("acked_by")?,
        owner: r.get("owner")?,
        ticket: r.get("ticket")?,
        note: r.get("note")?,
        resolved,
        estimated: r.get("estimated")?,
    })
}

/// With a range: incidents started in [from, to). Without: open and last 24 h.
pub fn incidents(c: &Connection, sla: &Sla, now: i64, range: Option<(i64, i64)>) -> Res<Vec<Incident>> {
    let (filter, a, b) = match range {
        Some((a, b)) => ("started>=?1 AND started<?2", a, b),
        None => ("resolved IS NULL OR resolved>=?1 AND ?2>0", now - 86400, 1),
    };
    let sql = format!("SELECT * FROM incidents WHERE {filter} ORDER BY resolved IS NOT NULL, severity, started DESC");
    c.prepare(&sql)?
        .query_map([a, b], |r| incident(r, sla, now))?
        .collect()
}

/// Acknowledge or update an incident. False if it does not exist.
pub fn update_incident(
    c: &Connection,
    id: i64,
    user: &str,
    owner: &str,
    ticket: &str,
    note: &str,
    now: i64,
) -> Res<bool> {
    let n = c.execute(
        "UPDATE incidents SET owner=?2, ticket=?3, note=?4,
         acked=COALESCE(acked, CASE WHEN resolved IS NULL THEN ?5 END),
         acked_by=COALESCE(acked_by, CASE WHEN resolved IS NULL THEN ?6 END)
         WHERE id=?1",
        params![id, owner, ticket, note, now, user],
    )?;
    Ok(n > 0)
}

pub fn audit(c: &Connection, ts: i64, user: &str, action: &str, detail: &str) -> Res<()> {
    c.execute(
        "INSERT INTO audit(ts,user,action,detail) VALUES(?1,?2,?3,?4)",
        params![ts, user, action, detail],
    )?;
    Ok(())
}

#[derive(serde::Serialize)]
pub struct AuditRow {
    pub ts: i64,
    pub user: String,
    pub action: String,
    pub detail: String,
}

pub fn audit_log(c: &Connection) -> Res<Vec<AuditRow>> {
    c.prepare("SELECT ts,user,action,detail FROM audit ORDER BY id DESC LIMIT 200")?
        .query_map([], |r| {
            Ok(AuditRow { ts: r.get(0)?, user: r.get(1)?, action: r.get(2)?, detail: r.get(3)? })
        })?
        .collect()
}

#[derive(Debug, serde::Serialize)]
pub struct DeviceReport {
    pub name: String,
    pub area: String,
    /// up / (up + down); maintenance, pending and unmonitored time are excluded.
    pub availability: Option<f64>,
    /// Share of the period for which the dashboard has data.
    pub coverage: f64,
    pub down_seconds: i64,
    pub up_seconds: i64,
    #[serde(skip)]
    pub monitor_id: String,
}

pub fn device_report(c: &Connection, from: i64, to: i64) -> Res<Vec<DeviceReport>> {
    let mut st = c.prepare("SELECT monitor_id,name,area,status,ts FROM events WHERE ts<?1 ORDER BY monitor_id,id")?;
    let rows: Vec<(String, String, String, u8, i64)> = st
        .query_map([to], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Res<_>>()?;
    let mut out = Vec::new();
    for group in rows.chunk_by(|a, b| a.0 == b.0) {
        let (mut up, mut down, mut known) = (0, 0, 0);
        for (i, e) in group.iter().enumerate() {
            let end = group.get(i + 1).map_or(to, |n| n.4);
            let secs = (end.min(to) - e.4.max(from)).max(0);
            match e.3 {
                0 => down += secs,
                1 => up += secs,
                _ => {}
            }
            if e.3 != UNKNOWN {
                known += secs;
            }
        }
        if known == 0 {
            continue;
        }
        let last = &group[group.len() - 1];
        out.push(DeviceReport {
            name: last.1.clone(),
            area: last.2.clone(),
            availability: (up + down > 0).then(|| up as f64 / (up + down) as f64),
            coverage: known as f64 / (to - from) as f64,
            down_seconds: down,
            up_seconds: up,
            monitor_id: last.0.clone(),
        });
    }
    out.sort_by(|a, b| a.availability.unwrap_or(2.0).total_cmp(&b.availability.unwrap_or(2.0)));
    Ok(out)
}

pub fn incident_by_id(c: &Connection, sla: &Sla, now: i64, id: i64) -> Res<Option<Incident>> {
    c.query_row("SELECT * FROM incidents WHERE id=?1", [id], |r| incident(r, sla, now)).optional()
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Ticket {
    pub sys_id: String,
    pub number: String,
    pub state: String,
    pub assignee: String,
    pub recovery_sent: bool,
}

pub fn snow_get(c: &Connection, incident: i64) -> Res<Option<Ticket>> {
    c.query_row("SELECT sys_id,number,state,assignee,recovery_sent FROM snow WHERE incident_id=?1", [incident], |r| {
        Ok(Ticket { sys_id: r.get(0)?, number: r.get(1)?, state: r.get(2)?, assignee: r.get(3)?, recovery_sent: r.get(4)? })
    })
    .optional()
}

pub fn snow_link(c: &Connection, incident: i64, sys_id: &str, number: &str) -> Res<()> {
    c.execute("INSERT OR REPLACE INTO snow(incident_id,sys_id,number) VALUES(?1,?2,?3)", params![incident, sys_id, number])?;
    c.execute("UPDATE incidents SET ticket=?2 WHERE id=?1", params![incident, number])?;
    Ok(())
}

pub fn snow_state(c: &Connection, incident: i64, state: &str, assignee: &str) -> Res<()> {
    c.execute("UPDATE snow SET state=?2, assignee=?3 WHERE incident_id=?1", params![incident, state, assignee])?;
    Ok(())
}

pub fn snow_recovered(c: &Connection, incident: i64) -> Res<()> {
    c.execute("UPDATE snow SET recovery_sent=1 WHERE incident_id=?1", [incident])?;
    Ok(())
}

/// Per time bucket and zone: (bucket start, zone, max devices down, average ping).
pub fn series(c: &Connection, from: i64, step: i64) -> Res<Vec<(i64, String, i64, Option<f64>)>> {
    c.prepare("SELECT (ts/?2)*?2 b, zone, MAX(down), AVG(ping) FROM samples WHERE ts>=?1 GROUP BY b, zone ORDER BY b")?
        .query_map([from, step], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect()
}

/// State segments (status, start, end) of one device inside [from, to).
pub fn segments(c: &Connection, id: &str, from: i64, to: i64) -> Res<Vec<(u8, i64, i64)>> {
    let rows: Vec<(u8, i64)> = c
        .prepare("SELECT status,ts FROM events WHERE monitor_id=?1 ORDER BY id")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Res<_>>()?;
    Ok(rows
        .iter()
        .enumerate()
        .map(|(i, e)| (e.0, e.1.max(from), rows.get(i + 1).map_or(to, |n| n.1).min(to)))
        .filter(|s| s.2 > s.1)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(status: u8) -> Vec<Monitor> {
        vec![Monitor { id: "1".into(), name: "sw".into(), severity: "P1".into(), status, ..Default::default() }]
    }

    #[test]
    fn incident_lifecycle_and_availability() {
        let mut c = open(":memory:").unwrap();
        let sla = Sla::from([("P1".to_string(), (1, 2))]);
        for t in (0..=600).step_by(30) {
            let status = if (300..450).contains(&t) { 0 } else { 1 };
            record(&mut c, &dev(status), t, 90).unwrap();
        }
        let i = incidents(&c, &sla, 600, Some((0, 1000))).unwrap();
        assert_eq!((i.len(), i[0].started, i[0].resolved), (1, 300, Some(450)));
        assert!(i[0].ack_breached && i[0].resolve_breached);
        let r = device_report(&c, 0, 600).unwrap();
        assert_eq!((r[0].availability, r[0].down_seconds), (Some(0.75), 150));
    }

    #[test]
    fn gap_is_not_counted_as_uptime() {
        let mut c = open(":memory:").unwrap();
        record(&mut c, &dev(1), 0, 90).unwrap();
        record(&mut c, &dev(1), 60, 90).unwrap();
        record(&mut c, &dev(1), 960, 90).unwrap();
        let r = device_report(&c, 0, 1000).unwrap();
        assert!((r[0].coverage - 0.1).abs() < 1e-9);
    }

    #[test]
    fn audit_is_append_only() {
        let c = open(":memory:").unwrap();
        audit(&c, 1, "a", "ack", "x").unwrap();
        assert!(c.execute("DELETE FROM audit", []).is_err());
    }
}
