//! Settings: the settings file (environment) as a base, overridden by what administrators save in the dashboard.
use std::{collections::{BTreeMap, HashMap}, env};

use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{auth::{self, Auth, Role}, db, snow, topology};

pub type Map = BTreeMap<String, String>;

pub struct Settings {
    pub auth: Auth,
    pub sla: db::Sla,
    /// Availability objective as a fraction
    pub slo: f64,
    pub tz_offset: i64,
    pub org: String,
    pub snow: Option<snow::Client>,
    pub topology: HashMap<String, String>,
    /// (content type, bytes) of the logo, if provided
    pub logo: Option<(String, Vec<u8>)>,
    raw: Map,
}

#[derive(Deserialize)]
#[serde(tag = "section", rename_all = "snake_case")]
pub enum Change {
    General { org: String, tz_hours: i64, target: f64 },
    /// severity -> (response, resolution) minutes
    Sla { targets: BTreeMap<String, (i64, i64)> },
    /// An empty password keeps the current one.
    SaveUser { name: String, role: String, #[serde(default)] password: String },
    DeleteUser { name: String },
    Snow {
        url: String, client_id: String, client_secret: String, user: String, password: String, group: String, caller: String,
        auto: Vec<String>, after: i64, auto_resolve: bool, close_code: String,
    },
    /// device name -> uplink name; empty = top of the tree, not listed = inferred
    Cabling { uplinks: HashMap<String, String> },
    /// Base64 of an SVG or PNG file; empty removes the logo
    Logo { data: String },
}

/// "P1:15:240,P2:30:480" = severity:response minutes:resolution minutes
fn parse_sla(text: &str) -> Result<db::Sla> {
    text.split(',')
        .map(|item| {
            let p: Vec<&str> = item.trim().split(':').collect();
            ensure!(p.len() == 3, "Bad SLA format: {item}");
            Ok((p[0].to_string(), (p[1].parse()?, p[2].parse()?)))
        })
        .collect()
}

pub fn from_environment() -> Map {
    env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect()
}

pub fn stored(c: &Connection) -> Result<Map> {
    let mut st = c.prepare("SELECT k,v FROM settings")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn logo_kind(data: &[u8]) -> Result<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok("image/png")
    } else if String::from_utf8_lossy(&data[..data.len().min(2000)]).contains("<svg") {
        Ok("image/svg+xml")
    } else {
        bail!("The logo must be an SVG or PNG file")
    }
}

impl Settings {
    /// An empty stored value removes the one from the file.
    pub fn build(base: &Map, stored: &Map) -> Result<Self> {
        let mut raw = base.clone();
        raw.extend(stored.clone());
        raw.retain(|_, v| !v.is_empty());
        let get = |k: &str, d: &str| raw.get(k).cloned().unwrap_or_else(|| d.to_string());

        let logo = match (raw.get("LOGO").map(String::as_str), raw.get("BRAND_LOGO")) {
            (Some("none"), _) | (None, None) => None,
            (Some(data), _) => Some(STANDARD.decode(data)?),
            (None, Some(path)) => Some(std::fs::read(path).with_context(|| format!("Cannot read {path}"))?),
        };
        let topology = match (raw.get("TOPOLOGY"), raw.get("TOPOLOGY_FILE")) {
            (Some(t), _) => serde_json::from_str(t)?,
            (None, Some(path)) => topology::parse_file(&std::fs::read_to_string(path).with_context(|| format!("Cannot read {path}"))?),
            (None, None) => HashMap::new(),
        };
        let target: f64 = get("AVAILABILITY_TARGET", "99.5").parse().context("AVAILABILITY_TARGET must be a number")?;
        ensure!((50.0..100.0).contains(&target), "The availability target must be at least 50 and below 100");
        let tz: i64 = get("TZ_OFFSET_HOURS", "7").parse().context("Invalid TZ_OFFSET_HOURS")?;
        ensure!((-12..=14).contains(&tz), "The time zone must be between -12 and +14 hours");
        Ok(Settings {
            auth: Auth::from_map(&raw)?,
            sla: parse_sla(&get("SLA", "P1:15:240,P2:30:480,P3:240:1440,P4:480:4320"))?,
            slo: target / 100.0,
            tz_offset: tz * 3600,
            org: get("ORG_NAME", "IT Operations"),
            snow: snow::Config::from_map(&raw)?.map(snow::Client::new).transpose()?,
            topology,
            logo: logo.map(|d| Ok::<_, anyhow::Error>((logo_kind(&d)?.to_string(), d))).transpose()?,
            raw,
        })
    }

    /// For the settings page. Secrets are reported only as set or not set.
    pub fn view(&self) -> Value {
        let get = |k: &str| self.raw.get(k).cloned().unwrap_or_default();
        json!({
            "org": self.org, "tz_hours": self.tz_offset / 3600, "target": self.slo * 100.0, "logo": self.logo.is_some(),
            "sla": self.sla, "topology": self.topology,
            "users": self.auth.users().map(|u| u.iter().map(|u| json!({ "name": u.name, "role": u.role })).collect::<Vec<_>>()),
            "snow": {
                "url": get("SNOW_URL"), "client_id": get("SNOW_CLIENT_ID"), "user": get("SNOW_USER"),
                "has_secret": !get("SNOW_CLIENT_SECRET").is_empty(), "has_password": !get("SNOW_PASSWORD").is_empty(),
                "group": get("SNOW_ASSIGNMENT_GROUP"), "caller": get("SNOW_CALLER"), "auto": get("SNOW_AUTO_SEVERITIES"),
                "after": self.raw.get("SNOW_CREATE_AFTER_SECONDS").and_then(|v| v.parse::<i64>().ok()).unwrap_or(120),
                "auto_resolve": get("SNOW_AUTO_RESOLVE") == "true",
                "close_code": self.raw.get("SNOW_CLOSE_CODE").cloned().unwrap_or_else(|| "Solution provided".into()),
            },
        })
    }

    /// The values to store for a change; the caller checks them by building new settings.
    pub fn apply(&self, change: Change) -> Result<Map> {
        let text = |v: &str, max: usize, what: &str| -> Result<String> {
            let v = v.trim();
            ensure!(v.len() <= max && !v.contains(['\n', '\r']), "{what} is too long");
            Ok(v.to_string())
        };
        let mut out = Map::new();
        let mut set = |k: &str, v: String| _ = out.insert(k.to_string(), v);
        match change {
            Change::General { org, tz_hours, target } => {
                ensure!(!org.trim().is_empty(), "The organisation name is required");
                set("ORG_NAME", text(&org, 60, "The organisation name")?);
                set("TZ_OFFSET_HOURS", tz_hours.to_string());
                set("AVAILABILITY_TARGET", target.to_string());
            }
            Change::Sla { targets } => {
                ensure!(targets.keys().eq(["P1", "P2", "P3", "P4"]), "Set targets for P1 to P4");
                ensure!(targets.values().all(|(a, b)| 0 < *a && a <= b && *b <= 525_600), "The resolution time must not be shorter than the response time");
                set("SLA", targets.iter().map(|(k, (a, b))| format!("{k}:{a}:{b}")).collect::<Vec<_>>().join(","));
            }
            Change::SaveUser { name, role, password } => {
                let role = Role::parse(&role)?;
                let mut users = self.auth.users().context("Users are managed by single sign-on")?.to_vec();
                let ok = !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || "._@-".contains(c));
                ensure!(ok, "User names may contain letters, digits and . _ @ -");
                ensure!(password.is_empty() || password.chars().count() >= 12, "The password must have at least 12 characters");
                match users.iter_mut().find(|u| u.name == name) {
                    Some(u) => {
                        u.role = role;
                        if !password.is_empty() {
                            u.password = auth::Password::hash(&password)?;
                        }
                    }
                    None => {
                        ensure!(!password.is_empty(), "A new user needs a password");
                        users.push(auth::Account { name, role, password: auth::Password::hash(&password)? });
                    }
                }
                set("USERS", auth::store(users)?);
            }
            Change::DeleteUser { name } => {
                let mut users = self.auth.users().context("Users are managed by single sign-on")?.to_vec();
                users.retain(|u| u.name != name);
                set("USERS", auth::store(users)?);
            }
            Change::Snow { url, client_id, client_secret, user, password, group, caller, auto, after, auto_resolve, close_code } => {
                let url = text(url.trim_end_matches('/'), 200, "The address")?;
                // A kept secret must not be sent to a different server.
                let moved = self.raw.get("SNOW_URL").map_or("", |u| u.trim_end_matches('/')) != url;
                for (key, id_key, id, secret) in [("SNOW_CLIENT_SECRET", "SNOW_CLIENT_ID", client_id, client_secret), ("SNOW_PASSWORD", "SNOW_USER", user, password)] {
                    let id = text(&id, 200, "The account")?;
                    if !secret.is_empty() || id.is_empty() {
                        set(key, if id.is_empty() { String::new() } else { secret });
                    } else {
                        ensure!(!moved || url.is_empty(), "Enter the password or client secret again for the new address");
                        ensure!(self.raw.contains_key(key) || url.is_empty(), "The password or client secret is required");
                    }
                    set(id_key, id);
                }
                ensure!(auto.iter().all(|s| ["P1", "P2", "P3", "P4"].contains(&s.as_str())), "Unknown severity");
                ensure!((0..=86400).contains(&after), "The delay must be 0 to 86400 seconds");
                set("SNOW_URL", url);
                set("SNOW_ASSIGNMENT_GROUP", text(&group, 200, "The assignment group")?);
                set("SNOW_CALLER", text(&caller, 200, "The caller")?);
                set("SNOW_AUTO_SEVERITIES", auto.join(","));
                set("SNOW_CREATE_AFTER_SECONDS", after.to_string());
                set("SNOW_AUTO_RESOLVE", auto_resolve.to_string());
                set("SNOW_CLOSE_CODE", text(&close_code, 100, "The close code")?);
            }
            Change::Cabling { uplinks } => {
                ensure!(uplinks.len() <= 5000 && uplinks.iter().all(|(a, b)| a != b), "A device cannot be its own uplink");
                for start in uplinks.keys() {
                    let mut at = start;
                    for _ in 0..=uplinks.len() {
                        match uplinks.get(at) {
                            Some(next) => at = next,
                            None => break,
                        }
                        ensure!(at != start, "These uplinks form a loop at {start}");
                    }
                }
                set("TOPOLOGY", serde_json::to_string(&uplinks)?);
            }
            Change::Logo { data } => {
                if data.is_empty() {
                    set("LOGO", "none".into());
                } else {
                    let bytes = STANDARD.decode(&data).context("Unreadable file")?;
                    ensure!(bytes.len() <= 300_000, "The logo must be smaller than 300 KB");
                    logo_kind(&bytes)?;
                    set("LOGO", data);
                }
            }
        }
        Ok(out)
    }
}

pub fn store(c: &mut Connection, values: &Map) -> Result<()> {
    let tx = c.transaction()?;
    for (k, v) in values {
        tx.execute("INSERT OR REPLACE INTO settings(k,v) VALUES(?1,?2)", params![k, v])?;
    }
    Ok(tx.commit()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(base: &[(&str, &str)]) -> Settings {
        Settings::build(&base.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), &Map::new()).unwrap()
    }
    fn change(v: Value) -> Change {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn one_admin_always_remains() {
        let s = with(&[("DASH_USERS", "an:pw:admin,tv:pw:viewer")]);
        assert!(s.apply(change(json!({ "section": "delete_user", "name": "an" }))).is_err());
        assert!(s.apply(change(json!({ "section": "save_user", "name": "an", "role": "viewer" }))).is_err());
        let v = s.apply(change(json!({ "section": "delete_user", "name": "tv" }))).unwrap();
        assert!(!v["USERS"].contains("pw\""), "passwords are stored hashed");
    }

    #[test]
    fn snow_secret_stays_with_its_server() {
        let s = with(&[("SNOW_URL", "https://a.example"), ("SNOW_USER", "u"), ("SNOW_PASSWORD", "p")]);
        let save = |url: &str, password: &str| {
            s.apply(change(json!({ "section": "snow", "url": url, "client_id": "", "client_secret": "", "user": "u", "password": password,
                "group": "", "caller": "", "auto": ["P1"], "after": 60, "auto_resolve": false, "close_code": "" })))
        };
        assert!(!save("https://a.example/", "").unwrap().contains_key("SNOW_PASSWORD"));
        assert!(save("https://b.example", "").is_err());
        assert!(save("https://b.example", "new").is_ok());
        assert!(!s.view().to_string().contains("\"p\""));
    }

    #[test]
    fn cabling_loops_are_refused() {
        let s = with(&[]);
        assert!(s.apply(change(json!({ "section": "cabling", "uplinks": { "a": "b", "b": "c", "c": "" } }))).is_ok());
        assert!(s.apply(change(json!({ "section": "cabling", "uplinks": { "a": "b", "b": "a", "x": "a" } }))).is_err());
    }
}
