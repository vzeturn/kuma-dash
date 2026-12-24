//! Authentication and roles. Production: SSO via reverse proxy (AUTH_MODE=proxy).
use axum::http::{header, HeaderMap};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{digest, pbkdf2, rand::{SecureRandom, SystemRandom}};
use serde::{Deserialize, Serialize};
use std::{num::NonZeroU32, sync::Mutex};
use subtle::ConstantTimeEq;

use crate::settings::Map;

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Operator,
    Admin,
}

impl Role {
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        Ok(match s {
            "viewer" => Role::Viewer,
            "operator" => Role::Operator,
            "admin" => Role::Admin,
            _ => anyhow::bail!("Role must be viewer, operator or admin"),
        })
    }
}

const ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Password {
    Hashed { salt: String, hash: String },
    /// Only from DASH_USERS in the settings file
    #[serde(skip)]
    Plain(String),
}

impl Password {
    pub fn hash(password: &str) -> anyhow::Result<Self> {
        let (mut salt, mut hash) = ([0; 16], [0; 32]);
        SystemRandom::new().fill(&mut salt).map_err(|_| anyhow::anyhow!("No random numbers"))?;
        pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, ROUNDS, &salt, password.as_bytes(), &mut hash);
        Ok(Password::Hashed { salt: STANDARD.encode(salt), hash: STANDARD.encode(hash) })
    }

    fn matches(&self, given: &str) -> bool {
        match self {
            Password::Plain(p) => same(given, p),
            Password::Hashed { salt, hash } => {
                let (Ok(salt), Ok(hash)) = (STANDARD.decode(salt), STANDARD.decode(hash)) else { return false };
                pbkdf2::verify(pbkdf2::PBKDF2_HMAC_SHA256, ROUNDS, &salt, given.as_bytes(), &hash).is_ok()
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub role: Role,
    pub password: Password,
}

/// Accounts as stored: every password hashed, and at least one administrator.
pub fn store(mut users: Vec<Account>) -> anyhow::Result<String> {
    anyhow::ensure!(users.iter().any(|u| u.role == Role::Admin), "At least one administrator must remain");
    for u in &mut users {
        if let Password::Plain(p) = &u.password {
            u.password = Password::hash(p)?;
        }
    }
    Ok(serde_json::to_string(&users)?)
}

#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub name: String,
    pub role: Role,
}

pub enum Auth {
    /// Read-only, for local trials.
    Open,
    /// Accounts, and digests of the sign-ins already verified (hashing is slow on purpose)
    Local(Vec<Account>, Mutex<Vec<Vec<u8>>>),
    Proxy { secret: String, header: String, operators: Vec<String>, admins: Vec<String> },
}

fn same(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

impl Auth {
    pub fn from_map(map: &Map) -> anyhow::Result<Self> {
        let get = |k: &str| map.get(k).cloned().unwrap_or_default();
        let list = |k: &str| get(k).split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect::<Vec<_>>();
        if get("AUTH_MODE") == "proxy" {
            let secret = get("PROXY_SECRET");
            anyhow::ensure!(secret.len() >= 24, "PROXY_SECRET must be at least 24 characters");
            let header = map.get("USER_HEADER").cloned().unwrap_or_else(|| "x-forwarded-email".into());
            return Ok(Auth::Proxy { secret, header, operators: list("OPERATORS"), admins: list("ADMINS") });
        }
        let users = if let Some(stored) = map.get("USERS") {
            serde_json::from_str(stored)?
        } else {
            let mut users = Vec::new();
            for item in get("DASH_USERS").split(',').filter(|s| !s.is_empty()) {
                let parts: Vec<&str> = item.split(':').collect();
                let [name, pass, role] = parts[..] else {
                    anyhow::bail!("DASH_USERS format is user:password:role,...");
                };
                users.push(Account { name: name.into(), role: Role::parse(role)?, password: Password::Plain(pass.into()) });
            }
            users
        };
        Ok(if users.is_empty() { Auth::Open } else { Auth::Local(users, Mutex::default()) })
    }

    /// None when users come from single sign-on.
    pub fn users(&self) -> Option<&[Account]> {
        match self {
            Auth::Open => Some(&[]),
            Auth::Local(users, _) => Some(users),
            Auth::Proxy { .. } => None,
        }
    }

    pub fn identify(&self, h: &HeaderMap) -> Option<User> {
        let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok());
        match self {
            Auth::Open => Some(User { name: "anonymous".into(), role: Role::Viewer }),
            Auth::Local(users, verified) => {
                let text = String::from_utf8(STANDARD.decode(get(header::AUTHORIZATION.as_str())?.strip_prefix("Basic ")?).ok()?).ok()?;
                let (name, given) = text.split_once(':')?;
                let user = users.iter().find(|u| u.name == name)?;
                let key = digest::digest(&digest::SHA256, text.as_bytes()).as_ref().to_vec();
                if !verified.lock().unwrap().contains(&key) {
                    if !user.password.matches(given) {
                        return None;
                    }
                    verified.lock().unwrap().push(key);
                }
                Some(User { name: user.name.clone(), role: user.role })
            }
            Auth::Proxy { secret, header, operators, admins } => {
                // The secret proves the request came through the proxy, not a forged header.
                if !same(get("x-proxy-secret")?, secret) {
                    return None;
                }
                let name = get(header)?.trim().to_lowercase();
                if name.is_empty() {
                    return None;
                }
                let role = if admins.contains(&name) {
                    Role::Admin
                } else if operators.contains(&name) {
                    Role::Operator
                } else {
                    Role::Viewer
                };
                Some(User { name, role })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_header_needs_secret() {
        let a = Auth::Proxy {
            secret: "s".repeat(24),
            header: "x-forwarded-email".into(),
            operators: vec!["op@x.com".into()],
            admins: vec![],
        };
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-email", "OP@x.com".parse().unwrap());
        assert!(a.identify(&h).is_none());
        h.insert("x-proxy-secret", "s".repeat(24).parse().unwrap());
        assert_eq!(a.identify(&h).unwrap().role, Role::Operator);
    }

    #[test]
    fn stored_accounts_sign_in() {
        let users = vec![Account { name: "an".into(), role: Role::Admin, password: Password::Plain("s:ecret".into()) }];
        let a = Auth::from_map(&Map::from([("USERS".into(), store(users).unwrap())])).unwrap();
        let try_it = |text: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::AUTHORIZATION, format!("Basic {}", STANDARD.encode(text)).parse().unwrap());
            a.identify(&h).is_some()
        };
        assert!(try_it("an:s:ecret") && try_it("an:s:ecret"));
        assert!(!try_it("an:wrong") && !try_it("bo:s:ecret") && !try_it("an"));
    }
}
