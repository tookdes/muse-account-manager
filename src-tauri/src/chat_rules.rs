//! Local-only rule settings, durable at-most-once reservations, and safety gate.
//! This database does not participate in account sync or cloud backups.
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
  Reply { contains: String, text: String },
  Site { host: String },
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
  pub id: String,
  pub enabled: bool,
  pub account: String,
  pub sessions: Vec<String>,
  pub action: Action,
}
pub fn valid_id(s: &str) -> bool {
  !s.is_empty()
    && s.len() <= 200
    && s
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b"-_:.".contains(&b))
    && !s.contains("..")
}
pub fn valid_host(s: &str) -> bool {
  s.contains('.')
    && s.len() <= 253
    && s.split('.').all(|v| {
      !v.is_empty()
        && v.len() <= 63
        && !v.starts_with('-')
        && !v.ends_with('-')
        && v
          .bytes()
          .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}
pub fn validate(rules: &[Rule]) -> Result<(), String> {
  if rules.len() > 128 {
    return Err("最多 128 条规则".into());
  }
  let mut ids = HashSet::new();
  for r in rules {
    if !valid_id(&r.id)
      || !ids.insert(&r.id)
      || !valid_id(&r.account)
      || r.sessions.is_empty()
      || r.sessions.len() > 32
      || r.sessions.iter().any(|s| !valid_id(s))
      || r.sessions.iter().collect::<HashSet<_>>().len() != r.sessions.len()
    {
      return Err("请选择账号和会话，规则或会话标识不正确".into());
    }
    match &r.action {
      Action::Reply { contains, text }
        if !contains.trim().is_empty()
          && contains.len() <= 512
          && !text.trim().is_empty()
          && text.len() <= 8192 =>
      {
        ()
      }
      Action::Site { host } if valid_host(host) => (),
      _ => return Err("关键词、回复或准确域名无效（不支持通配符）".into()),
    }
  }
  Ok(())
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Config {
  pub version: u64,
  pub rules: Vec<Rule>,
}
impl Config {
  pub fn enabled(&self) -> bool {
    self.rules.iter().any(|r| r.enabled)
  }
  pub fn selected<'a>(&'a self, account: &'a str, sid: &'a str) -> impl Iterator<Item = &'a Rule> {
    self
      .rules
      .iter()
      .filter(move |r| r.enabled && r.account == account && r.sessions.iter().any(|s| s == sid))
  }
}
pub fn db(dir: &Path) -> Result<Connection, String> {
  let c = Connection::open(dir.join("muse-chat-rules.db")).map_err(|e| e.to_string())?;
  c.execute_batch("CREATE TABLE IF NOT EXISTS config (id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL, rules TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS claims(account TEXT NOT NULL,sid TEXT NOT NULL,kind TEXT NOT NULL,event TEXT NOT NULL,PRIMARY KEY(account,sid,kind,event));
    CREATE TABLE IF NOT EXISTS fences(account TEXT NOT NULL,sid TEXT NOT NULL,node TEXT NOT NULL,fingerprint TEXT NOT NULL,PRIMARY KEY(account,sid));").map_err(|e|e.to_string())?;
  Ok(c)
}
pub fn load(dir: &Path) -> Result<Config, String> {
  if !dir
    .join("muse-chat-rules.db")
    .try_exists()
    .map_err(|e| e.to_string())?
  {
    return Ok(Config::default());
  }
  let row: Option<(u64, String)> = db(dir)?
    .query_row("SELECT version,rules FROM config WHERE id=1", [], |r| {
      Ok((r.get(0)?, r.get(1)?))
    })
    .optional()
    .map_err(|e| e.to_string())?;
  match row {
    None => Ok(Config::default()),
    Some((version, json)) => {
      let rules: Vec<Rule> = serde_json::from_str(&json).map_err(|e| e.to_string())?;
      validate(&rules)?;
      Ok(Config { version, rules })
    }
  }
}
pub fn save(dir: &Path, c: &Config, expected: u64) -> Result<(), String> {
  let mut d = db(dir)?;
  let tx = d.transaction().map_err(|e| e.to_string())?;
  let old: u64 = tx
    .query_row("SELECT version FROM config WHERE id=1", [], |r| r.get(0))
    .optional()
    .map_err(|e| e.to_string())?
    .unwrap_or(0);
  if old != expected {
    return Err("规则已变更，请重新打开后再保存".into());
  }
  tx.execute(
    "REPLACE INTO config VALUES(1,?1,?2)",
    params![
      c.version,
      serde_json::to_string(&c.rules).map_err(|e| e.to_string())?
    ],
  )
  .map_err(|e| e.to_string())?;
  tx.commit().map_err(|e| e.to_string())
}
pub fn fingerprint(text: &str) -> String {
  use sha2::{Digest, Sha256};
  format!("{:x}", Sha256::digest(text.trim().as_bytes()))
}
/// A fence blocks an echo/reply chain until a different human message is observed.
pub fn human(
  db: &Connection,
  account: &str,
  sid: &str,
  ids: &[&str],
  text: &str,
) -> Result<(), String> {
  if ids.is_empty() || text.trim().is_empty() {
    return Ok(());
  }
  let old: Option<(String, String)> = db
    .query_row(
      "SELECT node,fingerprint FROM fences WHERE account=? AND sid=?",
      params![account, sid],
      |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(|e| e.to_string())?;
  if let Some((node, fp)) = old {
    if !ids.contains(&node.as_str()) && fp != fingerprint(text) {
      db.execute(
        "DELETE FROM fences WHERE account=? AND sid=? AND node=?",
        params![account, sid, node],
      )
      .map_err(|e| e.to_string())?;
    }
  }
  Ok(())
}
/// Read-only status used by the rules UI; never exposes a reply's fingerprint.
pub fn fenced(db: &Connection, account: &str, sid: &str) -> Result<bool, String> {
  db.query_row(
    "SELECT EXISTS(SELECT 1 FROM fences WHERE account=? AND sid=?)",
    params![account, sid],
    |r| r.get::<_, bool>(0),
  )
  .map_err(|e| e.to_string())
}
/// Commit before dispatch. Ambiguous network results deliberately never retransmit.
pub fn claim(
  db: &mut Connection,
  c: &Config,
  account: &str,
  sid: &str,
  kind: &str,
  event: &str,
  reply: Option<(&str, &str)>,
) -> Result<bool, String> {
  let t = db.transaction().map_err(|e| e.to_string())?;
  let ver: u64 = t
    .query_row("SELECT version FROM config WHERE id=1", [], |r| r.get(0))
    .map_err(|e| e.to_string())?;
  if ver != c.version {
    return Ok(false);
  }
  if reply.is_some()
    && t
      .query_row(
        "SELECT EXISTS(SELECT 1 FROM fences WHERE account=? AND sid=?)",
        params![account, sid],
        |r| r.get::<_, bool>(0),
      )
      .map_err(|e| e.to_string())?
  {
    return Ok(false);
  }
  let n = t
    .execute(
      "INSERT OR IGNORE INTO claims VALUES(?,?,?,?)",
      params![account, sid, kind, event],
    )
    .map_err(|e| e.to_string())?;
  if n == 0 {
    return Ok(false);
  }
  if let Some((node, txt)) = reply {
    t.execute(
      "REPLACE INTO fences VALUES(?,?,?,?)",
      params![account, sid, node, fingerprint(txt)],
    )
    .map_err(|e| e.to_string())?;
  }
  t.commit().map_err(|e| e.to_string())?;
  Ok(true)
}
