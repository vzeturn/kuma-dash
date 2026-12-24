//! Manages Uptime Kuma over its own Socket.IO interface (it has no REST API for this).
//! Uses the HTTP long-polling transport: one short session per request, no extra dependency.
use std::{collections::HashMap, sync::Mutex, time::Duration};

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

pub struct Client {
    base: String,
    user: String,
    password: String,
    http: reqwest::Client,
    token: Mutex<Option<String>>,
}

/// One signed-in connection. Lists that Kuma pushes after sign-in are collected in `events`.
pub struct Session<'a> {
    client: &'a Client,
    sid: String,
    next: u32,
    acks: HashMap<u32, Value>,
    events: HashMap<String, Value>,
}

#[derive(Deserialize)]
pub struct Device {
    #[serde(default)]
    pub id: Option<i64>,
    pub name: String,
    /// ping, port or http; other existing types keep their own settings
    pub kind: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub port: Option<u16>,
    pub interval: u32,
    pub retries: u32,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    SaveDevices { devices: Vec<Device> },
    DeleteDevice { id: i64 },
    Pause { id: i64 },
    Resume { id: i64 },
    /// `from` and `to` are UTC, "YYYY-MM-DD HH:MM:SS"
    AddMaintenance { title: String, from: String, to: String, devices: Vec<i64> },
    DeleteMaintenance { id: i64 },
    AddAlert { config: serde_json::Map<String, Value> },
    TestAlert { id: i64 },
    DeleteAlert { id: i64 },
}

impl Action {
    /// Operators run the shift; only administrators change what is monitored and who is alerted.
    pub fn operator_may(&self) -> bool {
        matches!(self, Action::Pause { .. } | Action::Resume { .. } | Action::AddMaintenance { .. } | Action::DeleteMaintenance { .. })
    }

    /// Audit text. Never includes alert settings: they hold passwords and webhook addresses.
    pub fn describe(&self) -> String {
        match self {
            Action::SaveDevices { devices } => {
                let names: Vec<_> = devices.iter().take(20).map(|d| format!("{} ({})", d.name, d.target)).collect();
                format!("save {} device(s): {}", devices.len(), names.join(", "))
            }
            Action::DeleteDevice { id } => format!("delete device {id}"),
            Action::Pause { id } => format!("pause device {id}"),
            Action::Resume { id } => format!("resume device {id}"),
            Action::AddMaintenance { title, from, to, devices } => format!("maintenance '{title}' {from} to {to} UTC, devices {devices:?}"),
            Action::DeleteMaintenance { id } => format!("delete maintenance {id}"),
            Action::AddAlert { config } => format!("add alert channel '{}'", config.get("name").and_then(Value::as_str).unwrap_or("")),
            Action::TestAlert { id } => format!("test alert channel {id}"),
            Action::DeleteAlert { id } => format!("delete alert channel {id}"),
        }
    }
}

fn valid_time(s: &str) -> bool {
    s.len() == 19 && s.bytes().zip(b"0000-00-00 00:00:00").all(|(c, p)| if *p == b'0' { c.is_ascii_digit() } else { c == *p })
}

/// What the Kuma web page sends for a new ping monitor.
fn blank_monitor() -> Value {
    json!({
        "type": "ping", "name": "", "parent": null, "url": "https://", "wsSubprotocol": "", "method": "GET", "protocol": null,
        "location": "world", "ipFamily": null, "resendInterval": 0, "retryOnlyOnStatusCodeFailure": false,
        "notificationIDList": {}, "ignoreTls": false, "upsideDown": false, "expiryNotification": false,
        "domainExpiryNotification": false, "maxredirects": 10, "accepted_statuscodes": ["200-299"], "saveResponse": false,
        "saveErrorResponse": false, "responseMaxLength": 1024, "dns_resolve_type": "A", "dns_resolve_server": "",
        "docker_container": "", "docker_host": null, "proxyId": null, "authMethod": null, "httpBodyEncoding": "json",
        "kafkaProducerBrokers": [], "kafkaProducerSaslOptions": { "mechanism": "None" }, "cacheBust": false,
        "rabbitmqNodes": [], "conditions": [], "ping_count": 1, "ping_numeric": true, "packetSize": 56,
        "ping_per_request_timeout": 2,
    })
}

fn apply(m: &mut Value, d: &Device) -> Result<()> {
    let name = d.name.trim();
    let target = d.target.trim();
    ensure!(!name.is_empty() && name.len() <= 100, "The name must have 1 to 100 characters");
    ensure!((20..=86400).contains(&d.interval), "The interval must be 20 to 86400 seconds");
    ensure!(d.retries <= 20, "Retries must be 0 to 20");
    m["name"] = name.into();
    m["interval"] = d.interval.into();
    m["retryInterval"] = d.interval.into();
    m["maxretries"] = d.retries.into();
    match d.kind.as_str() {
        "http" => {
            ensure!(target.starts_with("http://") || target.starts_with("https://"), "The address must start with http:// or https://");
            m["url"] = target.into();
            m["timeout"] = (d.interval * 4 / 5).into();
        }
        "ping" | "port" => {
            // Kuma passes this to the ping program, so only plain host names and addresses.
            let ok = target.starts_with(|c: char| c.is_ascii_alphanumeric() || c == ':')
                && target.len() <= 253
                && target.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c));
            ensure!(ok, "'{target}' is not a valid IP address or host name");
            m["hostname"] = target.into();
            if d.kind == "port" {
                m["port"] = d.port.filter(|p| *p > 0).context("The TCP port is required")?.into();
            } else {
                m["timeout"] = 10.into();
            }
        }
        other => {
            ensure!(d.id.is_some() && m["type"] == other, "Check type '{other}' cannot be created here");
            return Ok(());
        }
    }
    m["type"] = d.kind.as_str().into();
    Ok(())
}

impl Client {
    pub fn new(base: &str, user: String, password: String) -> Result<Self> {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(35)).redirect(reqwest::redirect::Policy::none()).build()?;
        Ok(Client { base: base.trim_end_matches('/').to_string(), user, password, http, token: Mutex::default() })
    }

    async fn open(&self) -> Result<Session<'_>> {
        let url = format!("{}/socket.io/?EIO=4&transport=polling", self.base);
        let text = self.http.get(&url).send().await.context("Cannot reach Uptime Kuma")?.error_for_status()?.text().await?;
        let hello: Value = serde_json::from_str(text.strip_prefix('0').context("Unexpected answer from Uptime Kuma")?)?;
        let sid = hello["sid"].as_str().context("Uptime Kuma gave no session")?.to_string();
        let mut s = Session { client: self, sid, next: 0, acks: HashMap::new(), events: HashMap::new() };
        s.post("40".into()).await?;
        // Kuma drops anything sent before it has finished its greeting.
        s.event("info").await?;
        Ok(s)
    }

    /// Creates the first Kuma account on a new installation. Does nothing when an account exists.
    pub async fn setup(&self) -> Result<()> {
        let mut s = self.open().await?;
        if s.call("needSetup", json!([])).await? == true {
            s.ask("setup", json!([self.user, self.password])).await?;
            println!("Uptime Kuma account '{}' created", self.user);
        }
        s.close().await;
        self.sign_in().await?.close().await;
        println!("Uptime Kuma is connected"); // install.sh waits for this line
        Ok(())
    }

    async fn sign_in(&self) -> Result<Session<'_>> {
        let mut s = self.open().await?;
        let token = self.token.lock().unwrap().clone();
        if let Some(t) = token {
            if s.call("loginByToken", json!([t])).await?["ok"] == true {
                return Ok(s);
            }
        }
        let r = s.call("login", json!([{ "username": self.user, "password": self.password, "token": "" }])).await?;
        ensure!(r["tokenRequired"] != true, "The Uptime Kuma account uses two-factor sign-in; use an account without it");
        ensure!(r["ok"] == true, "Uptime Kuma rejected KUMA_USER or KUMA_PASSWORD");
        *self.token.lock().unwrap() = r["token"].as_str().map(String::from);
        Ok(s)
    }

    /// Everything the management page shows. Alert settings are left out: they contain secrets.
    pub async fn overview(&self) -> Result<Value> {
        let mut s = self.sign_in().await?;
        let monitors = s.event("monitorList").await?;
        let alerts = s.event("notificationList").await?;
        let maintenance = s.event("maintenanceList").await?;
        s.close().await;
        let devices: Vec<Value> = values(&monitors)
            .map(|m| {
                let http = m["type"] == "http";
                json!({ "id": m["id"], "name": m["name"], "kind": m["type"], "target": if http { &m["url"] } else { &m["hostname"] },
                    "port": m["port"], "interval": m["interval"], "retries": m["maxretries"],
                    "active": m["active"] == true || m["active"] == 1 })
            })
            .collect();
        let alerts: Vec<Value> = values(&alerts)
            .map(|n| {
                let c = alert_config(n);
                json!({ "id": n["id"], "name": n["name"], "kind": c["type"], "default": n["isDefault"] })
            })
            .collect();
        let maintenance: Vec<Value> = values(&maintenance)
            .map(|m| json!({ "id": m["id"], "title": m["title"], "status": m["status"], "range": m["timeslotList"][0] }))
            .collect();
        Ok(json!({ "devices": devices, "alerts": alerts, "maintenance": maintenance }))
    }

    /// Returns one message per item that could not be done.
    pub async fn run(&self, action: Action) -> Result<Vec<String>> {
        let mut s = self.sign_in().await?;
        let result = s.run(action).await;
        s.close().await;
        result
    }
}

fn values(list: &Value) -> Box<dyn Iterator<Item = &Value> + '_> {
    match list {
        Value::Array(a) => Box::new(a.iter()),
        Value::Object(o) => Box::new(o.values()),
        _ => Box::new(std::iter::empty()),
    }
}

fn alert_config(n: &Value) -> Value {
    n["config"].as_str().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default()
}

impl Session<'_> {
    fn url(&self) -> String {
        format!("{}/socket.io/?EIO=4&transport=polling&sid={}", self.client.base, self.sid)
    }

    async fn post(&self, body: String) -> Result<()> {
        self.client.http.post(self.url()).header("content-type", "text/plain;charset=UTF-8").body(body).send().await?.error_for_status()?;
        Ok(())
    }

    async fn close(self) {
        let _ = self.post("1".into()).await;
    }

    async fn receive(&mut self) -> Result<()> {
        let text = self.client.http.get(self.url()).send().await?.error_for_status()?.text().await?;
        for packet in text.split('\u{1e}') {
            if packet == "2" {
                self.post("3".into()).await?; // heartbeat
            } else if let Some(body) = packet.strip_prefix("42") {
                if let Ok(Value::Array(mut a)) = serde_json::from_str(body) {
                    if let (Some(name), true) = (a[0].as_str().map(String::from), a.len() > 1) {
                        self.events.insert(name, a.swap_remove(1));
                    }
                }
            } else if let Some(body) = packet.strip_prefix("43") {
                let (id, args) = body.split_at(body.find('[').unwrap_or(body.len()));
                let args: Value = serde_json::from_str(args).unwrap_or_default();
                self.acks.insert(id.parse().unwrap_or(u32::MAX), args[0].clone());
            } else if packet == "1" || packet.starts_with("41") {
                bail!("Uptime Kuma closed the connection");
            }
        }
        Ok(())
    }

    /// Emit an event and wait for its reply.
    async fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        let mut list = vec![Value::from(name)];
        list.extend(args.as_array().cloned().unwrap_or_default());
        self.post(format!("42{id}{}", Value::from(list))).await?;
        let wait = async {
            loop {
                if let Some(v) = self.acks.remove(&id) {
                    return Ok(v);
                }
                self.receive().await?;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), wait).await.with_context(|| format!("Uptime Kuma did not answer '{name}'"))?
    }

    /// `call`, turning Kuma's `ok: false` into an error.
    async fn ask(&mut self, name: &str, args: Value) -> Result<Value> {
        let r = self.call(name, args).await?;
        ensure!(r["ok"] == true, "{}", r["msg"].as_str().unwrap_or("Uptime Kuma refused the change"));
        Ok(r)
    }

    async fn event(&mut self, name: &str) -> Result<Value> {
        let wait = async {
            loop {
                if let Some(v) = self.events.get(name) {
                    return Ok(v.clone());
                }
                self.receive().await?;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait).await.with_context(|| format!("Uptime Kuma did not send '{name}'"))?
    }

    async fn run(&mut self, action: Action) -> Result<Vec<String>> {
        match action {
            Action::SaveDevices { devices } => return self.save(devices).await,
            Action::DeleteDevice { id } => self.ask("deleteMonitor", json!([id])).await?,
            Action::Pause { id } => self.ask("pauseMonitor", json!([id])).await?,
            Action::Resume { id } => self.ask("resumeMonitor", json!([id])).await?,
            Action::AddMaintenance { title, from, to, devices } => {
                ensure!(!title.trim().is_empty() && title.len() <= 100, "The title must have 1 to 100 characters");
                ensure!(valid_time(&from) && valid_time(&to) && from < to, "The end must be after the start");
                ensure!(!devices.is_empty(), "Select at least one device");
                let r = self
                    .ask("addMaintenance", json!([{ "title": title.trim(), "description": "", "strategy": "single", "intervalDay": 1,
                        "timezoneOption": "UTC", "active": true, "dateRange": [from, to],
                        "timeRange": [{ "hours": 0, "minutes": 0 }, { "hours": 0, "minutes": 0 }],
                        "weekdays": [], "daysOfMonth": [], "cron": "", "durationMinutes": 0 }]))
                    .await?;
                let list: Vec<Value> = devices.iter().map(|id| json!({ "id": id })).collect();
                self.ask("addMonitorMaintenance", json!([r["maintenanceID"], list])).await?
            }
            Action::DeleteMaintenance { id } => self.ask("deleteMaintenance", json!([id])).await?,
            Action::AddAlert { config } => {
                let name = config.get("name").and_then(Value::as_str).unwrap_or("").trim();
                ensure!(!name.is_empty() && name.len() <= 100, "The name must have 1 to 100 characters");
                let kind = config.get("type").and_then(Value::as_str).unwrap_or("");
                ensure!(["smtp", "teams", "telegram", "webhook"].contains(&kind), "Unknown alert channel type");
                self.ask("addNotification", json!([config, null])).await?
            }
            Action::TestAlert { id } => {
                let list = self.event("notificationList").await?;
                let config = values(&list).find(|n| n["id"] == id).map(alert_config).context("This alert channel no longer exists")?;
                self.ask("testNotification", json!([config])).await?
            }
            Action::DeleteAlert { id } => self.ask("deleteNotification", json!([id])).await?,
        };
        Ok(vec![])
    }

    async fn save(&mut self, devices: Vec<Device>) -> Result<Vec<String>> {
        ensure!(!devices.is_empty() && devices.len() <= 500, "Save 1 to 500 devices at a time");
        let single = devices.len() == 1;
        let current = self.event("monitorList").await?;
        let alerts = self.event("notificationList").await?;
        let mut names: HashMap<String, i64> =
            values(&current).filter_map(|m| Some((m["name"].as_str()?.to_lowercase(), m["id"].as_i64()?))).collect();
        let mut failed = Vec::new();
        for d in devices {
            match self.save_one(&d, &names, &alerts).await {
                Ok(id) => _ = names.insert(d.name.trim().to_lowercase(), id),
                Err(e) if single => return Err(e),
                Err(e) => failed.push(format!("{}: {e}", d.name)),
            }
        }
        Ok(failed)
    }

    async fn save_one(&mut self, d: &Device, names: &HashMap<String, i64>, alerts: &Value) -> Result<i64> {
        let same = names.get(&d.name.trim().to_lowercase());
        ensure!(same.is_none() || same == d.id.as_ref(), "A device with this name already exists");
        let r = if let Some(id) = d.id {
            let mut m = self.ask("getMonitor", json!([id])).await?["monitor"].take();
            apply(&mut m, d)?;
            self.ask("editMonitor", json!([m])).await?
        } else {
            let mut m = blank_monitor();
            for n in values(alerts).filter(|n| n["isDefault"] == true || n["isDefault"] == 1) {
                m["notificationIDList"][n["id"].to_string()] = true.into();
            }
            apply(&mut m, d)?;
            self.ask("add", json!([m])).await?
        };
        r["monitorID"].as_i64().context("Uptime Kuma returned no device number")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(kind: &str, target: &str) -> Device {
        Device { id: None, name: "B1-OF-F1-AP-01".into(), kind: kind.into(), target: target.into(), port: None, interval: 60, retries: 1 }
    }

    #[test]
    fn targets_are_checked() {
        let ok = |k, t| apply(&mut blank_monitor(), &device(k, t)).is_ok();
        assert!(ok("ping", "10.0.0.1") && ok("ping", "printer-01.local") && ok("ping", "fe80::1") && ok("http", "https://a.b/c"));
        assert!(!ok("ping", "") && !ok("ping", "-f 10.0.0.1") && !ok("ping", "a;b") && !ok("http", "file:///etc/passwd"));
        assert!(!ok("port", "10.0.0.1"), "a TCP check needs a port");
        assert!(!ok("docker", "x"));
    }

    #[test]
    fn times_are_checked() {
        assert!(valid_time("2026-12-24 01:00:00"));
        assert!(!valid_time("2026-12-24T01:00:00") && !valid_time("tomorrow"));
    }
}
