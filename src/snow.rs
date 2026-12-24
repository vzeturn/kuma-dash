//! ServiceNow Table API client and incident synchronisation.
use crate::{db, now, topology, web::App};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

pub struct Config {
    pub url: String,
    auth: Credentials,
    assignment_group: String,
    caller: String,
    auto_severities: Vec<String>,
    create_after: i64,
    auto_resolve: bool,
    close_code: String,
}

enum Credentials {
    Basic(String, String),
    OAuth(String, String),
}

impl Config {
    /// None when SNOW_URL is not set.
    pub fn from_map(map: &crate::settings::Map) -> Result<Option<Self>> {
        let get = |k: &str| map.get(k).cloned().unwrap_or_default();
        let url = get("SNOW_URL").trim_end_matches('/').to_string();
        if url.is_empty() {
            return Ok(None);
        }
        // Plain HTTP is accepted for a local mock only.
        anyhow::ensure!(
            url.starts_with("https://") || url.starts_with("http://127.0.0.1"),
            "SNOW_URL must use https"
        );
        let auth = if !get("SNOW_CLIENT_ID").is_empty() {
            Credentials::OAuth(get("SNOW_CLIENT_ID"), get("SNOW_CLIENT_SECRET"))
        } else {
            anyhow::ensure!(!get("SNOW_USER").is_empty(), "Set SNOW_CLIENT_ID or SNOW_USER");
            Credentials::Basic(get("SNOW_USER"), get("SNOW_PASSWORD"))
        };
        Ok(Some(Config {
            url,
            auth,
            assignment_group: get("SNOW_ASSIGNMENT_GROUP"),
            caller: get("SNOW_CALLER"),
            auto_severities: get("SNOW_AUTO_SEVERITIES").split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            create_after: map.get("SNOW_CREATE_AFTER_SECONDS").and_then(|v| v.parse().ok()).unwrap_or(120),
            auto_resolve: get("SNOW_AUTO_RESOLVE") == "true",
            close_code: map.get("SNOW_CLOSE_CODE").cloned().unwrap_or_else(|| "Solution provided".into()),
        }))
    }
}

pub struct Client {
    pub cfg: Config,
    http: reqwest::Client,
}

/// Serialises writes so one incident cannot create two tickets, also while settings change.
static WRITES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub enum Action {
    Create,
    Note(String),
    Resolve(String),
}

impl Client {
    pub fn new(cfg: Config) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Client { cfg, http })
    }

    async fn request(&self, method: reqwest::Method, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<Value> {
        let url = reqwest::Url::parse_with_params(&format!("{}{path}", self.cfg.url), query)?;
        let mut req = self.http.request(method, url).header("accept", "application/json");
        req = match &self.cfg.auth {
            Credentials::Basic(u, p) => req.basic_auth(u, Some(p)),
            Credentials::OAuth(id, secret) => {
                let form = reqwest::Url::parse_with_params(
                    "http://x",
                    [("grant_type", "client_credentials"), ("client_id", id), ("client_secret", secret)],
                )?;
                let token: Value = self
                    .http
                    .post(format!("{}/oauth_token.do", self.cfg.url))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(form.query().unwrap_or_default().to_string())
                    .send()
                    .await?
                    .error_for_status()
                    .context("ServiceNow token request")?
                    .text()
                    .await
                    .map(|t| serde_json::from_str(&t))??;
                req.bearer_auth(token["access_token"].as_str().context("No access_token")?)
            }
        };
        if let Some(b) = body {
            req = req.header("content-type", "application/json").body(b.to_string());
        }
        let res = req.send().await?;
        let status = res.status();
        let text = res.text().await?;
        anyhow::ensure!(status.is_success(), "ServiceNow HTTP {}: {}", status.as_u16(), text.chars().take(200).collect::<String>());
        Ok(serde_json::from_str::<Value>(&text).context("ServiceNow did not return JSON")?["result"].clone())
    }

    /// Reads one incident to prove that the address and account work.
    pub async fn test(&self) -> Result<()> {
        self.request(reqwest::Method::GET, "/api/now/table/incident", &[("sysparm_limit", "1"), ("sysparm_fields", "number")], None).await?;
        Ok(())
    }

    async fn create(&self, app: &App, i: &db::Incident) -> Result<()> {
        let correlation = format!("kuma-dash-{}-{}", i.id, i.started);
        // Reuse a ticket created earlier whose answer was lost.
        let query = format!("correlation_id={correlation}");
        let found = self
            .request(reqwest::Method::GET, "/api/now/table/incident", &[("sysparm_query", &query), ("sysparm_limit", "1")], None)
            .await?;
        let record = if let Some(r) = found.get(0) {
            r.clone()
        } else {
            let (impact, urgency) = match i.severity.as_str() {
                "P1" => ("1", "1"),
                "P2" => ("2", "1"),
                "P3" => ("2", "2"),
                _ => ("3", "3"),
            };
            let mut body = json!({
                "short_description": format!("[{}] {} down - {}", i.severity, i.name, i.area),
                "description": format!("Device: {}\nLocation: {}\nSeverity: {}\nDetected by local IT monitoring.", i.name, i.area, i.severity),
                "impact": impact, "urgency": urgency,
                "correlation_id": correlation, "correlation_display": "kuma-dash",
            });
            if !self.cfg.assignment_group.is_empty() {
                body["assignment_group"] = self.cfg.assignment_group.clone().into();
            }
            if !self.cfg.caller.is_empty() {
                body["caller_id"] = self.cfg.caller.clone().into();
            }
            self.request(reqwest::Method::POST, "/api/now/table/incident", &[("sysparm_input_display_value", "true")], Some(body))
                .await?
        };
        let sys_id = record["sys_id"].as_str().context("ServiceNow returned no sys_id")?;
        let number = record["number"].as_str().context("ServiceNow returned no number")?;
        db::snow_link(&app.db.lock().unwrap(), i.id, sys_id, number)?;
        Ok(())
    }

    async fn patch(&self, sys_id: &str, body: Value) -> Result<()> {
        self.request(reqwest::Method::PATCH, &format!("/api/now/table/incident/{sys_id}"), &[("sysparm_input_display_value", "true")], Some(body))
            .await?;
        Ok(())
    }

    async fn resolve(&self, sys_id: &str, note: &str) -> Result<()> {
        self.patch(sys_id, json!({ "state": "Resolved", "close_code": self.cfg.close_code, "close_notes": note })).await
    }

    /// Read state and assignee back from ServiceNow.
    async fn refresh(&self, app: &App, incident: i64, sys_id: &str) -> Result<()> {
        let r = self
            .request(
                reqwest::Method::GET,
                &format!("/api/now/table/incident/{sys_id}"),
                &[("sysparm_display_value", "true"), ("sysparm_fields", "state,assigned_to")],
                None,
            )
            .await?;
        let assignee = r["assigned_to"]["display_value"].as_str().or_else(|| r["assigned_to"].as_str()).unwrap_or("");
        db::snow_state(&app.db.lock().unwrap(), incident, r["state"].as_str().unwrap_or(""), assignee)?;
        Ok(())
    }

    /// Operator action from the dashboard.
    pub async fn act(&self, app: &App, id: i64, user: &str, action: Action) -> Result<()> {
        let _guard = WRITES.lock().await;
        let (incident, link) = {
            let c = app.db.lock().unwrap();
            (db::incident_by_id(&c, &app.conf().sla, now(), id)?.context("Incident not found")?, db::snow_get(&c, id)?)
        };
        match (action, link) {
            (Action::Create, None) => self.create(app, &incident).await?,
            (Action::Create, Some(_)) => anyhow::bail!("A ticket already exists"),
            (Action::Note(text), Some(l)) => self.patch(&l.sys_id, json!({ "work_notes": format!("{user}: {text}") })).await?,
            (Action::Resolve(text), Some(l)) => {
                anyhow::ensure!(incident.resolved.is_some(), "The device has not recovered yet");
                self.resolve(&l.sys_id, &format!("{user}: {text}")).await?
            }
            _ => anyhow::bail!("Create the ticket first"),
        }
        let link = db::snow_get(&app.db.lock().unwrap(), id)?;
        if let Some(l) = link {
            self.refresh(app, id, &l.sys_id).await?;
        }
        Ok(())
    }

    /// One background pass: auto-create, recovery note, status sync.
    async fn sync(&self, app: &App) -> Result<()> {
        let t = now();
        let monitors = app.live.lock().unwrap().monitors.clone();
        let conf = app.conf();
        let uplinks = topology::uplinks(&monitors, &conf.topology);
        let list = db::incidents(&app.db.lock().unwrap(), &conf.sla, t, None)?;
        for i in list {
            let _guard = WRITES.lock().await;
            let link = db::snow_get(&app.db.lock().unwrap(), i.id)?;
            let result: Result<()> = async {
                match &link {
                    None => {
                        // Devices behind a failed uplink get no ticket of their own.
                        let behind = uplinks
                            .get(&i.monitor_id)
                            .and_then(|u| u.0.as_ref())
                            .is_some_and(|up| monitors.iter().any(|m| &m.id == up && m.status == 0));
                        if i.resolved.is_none() && !behind && t - i.started >= self.cfg.create_after && self.cfg.auto_severities.contains(&i.severity) {
                            self.create(app, &i).await?;
                            db::audit(&app.db.lock().unwrap(), t, "system", "snow-auto-create", &format!("#{}", i.id))?;
                        }
                    }
                    Some(l) => {
                        if i.resolved.is_some() && !l.recovery_sent && !i.estimated {
                            let note = "Monitoring reports the device is reachable again.";
                            if self.cfg.auto_resolve {
                                self.resolve(&l.sys_id, note).await?;
                            } else {
                                self.patch(&l.sys_id, json!({ "work_notes": note })).await?;
                            }
                            db::snow_recovered(&app.db.lock().unwrap(), i.id)?;
                        }
                        self.refresh(app, i.id, &l.sys_id).await?;
                    }
                }
                Ok(())
            }
            .await;
            if let Err(e) = result {
                eprintln!("ServiceNow sync failed for incident #{}: {e:#}", i.id);
                *app.snow_error.lock().unwrap() = Some(e.to_string());
                return Ok(());
            }
        }
        *app.snow_error.lock().unwrap() = None;
        Ok(())
    }
}

pub async fn run(app: Arc<App>) -> Result<()> {
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    loop {
        tick.tick().await;
        if let Some(client) = &app.conf().snow {
            if let Err(e) = client.sync(&app).await {
                eprintln!("ServiceNow sync failed: {e:#}");
            }
        }
    }
}
