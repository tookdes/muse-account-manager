//! Decode only identified session history messages and explicitly scoped network grants.
//! A tool result, purchase confirmation, or text saying “允许” is NOT a site card.
use crate::chat_rules::{valid_host, valid_id};
use serde_json::Value as V;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, serde::Serialize)]
pub struct Session {
  pub id: String,
  pub title: String,
  pub primary: bool,
}
fn inner(v: &V) -> Result<&V, String> {
  if v.get("ok").and_then(V::as_bool) == Some(false) {
    return Err("Muse 返回失败".into());
  }
  let r = v.get("result").unwrap_or(v);
  if r.get("ok").and_then(V::as_bool) == Some(false) {
    return Err("Muse 返回失败".into());
  }
  Ok(r.get("data").unwrap_or(r))
}
fn strf<'a>(v: &'a V, k: &str) -> Option<&'a str> {
  v.get(k)?.as_str().map(str::trim).filter(|s| !s.is_empty())
}
pub fn sessions(v: &V) -> Result<Vec<Session>, String> {
  let r = inner(v)?;
  let rows = r
    .get("sessions")
    .unwrap_or(r)
    .as_array()
    .ok_or("未识别会话列表")?;
  let mut result = Vec::new();
  let mut seen = HashSet::new();
  for row in rows {
    if ["archived", "deleted", "is_archived", "is_deleted"]
      .iter()
      .any(|k| row.get(*k).and_then(V::as_bool) == Some(true))
    {
      continue;
    }
    let Some(id) = strf(row, "session_id")
      .or_else(|| strf(row, "id"))
      .filter(|s| valid_id(s))
    else {
      continue;
    };
    if !seen.insert(id) {
      continue;
    }
    let primary = row.get("is_primary").and_then(V::as_bool) == Some(true);
    result.push(Session {
      id: id.into(),
      primary,
      title: strf(row, "title")
        .unwrap_or(if primary {
          "主聊天"
        } else {
          "未命名会话"
        })
        .chars()
        .take(150)
        .collect(),
    });
  }
  result.sort_by(|a, b| {
    b.primary
      .cmp(&a.primary)
      .then(a.title.cmp(&b.title))
      .then(a.id.cmp(&b.id))
  });
  Ok(result)
}
fn own_fields<'a>(obj: &'a V) -> impl Iterator<Item = &'a str> {
  [
    "session_id",
    "sessionId",
    "conversation_id",
    "conversationId",
  ]
  .into_iter()
  .filter_map(move |k| strf(obj, k))
}
/// The caller specifically queried /chat/history?session_id=… . Reject contradicted ownership.
/// For the account-wide approvals endpoint we instead require positive ownership below.
fn same_session(row: &V, sid: &str) -> bool {
  let payload = row.get("payload").unwrap_or(&V::Null);
  [
    row,
    payload,
    row.get("metadata").unwrap_or(&V::Null),
    payload.get("metadata").unwrap_or(&V::Null),
  ]
  .into_iter()
  .all(|obj| {
    [
      "session_id",
      "sessionId",
      "conversation_id",
      "conversationId",
    ]
    .into_iter()
    .all(|k| obj.get(k).is_none_or(|v| v.as_str() == Some(sid)))
  })
}
#[derive(Debug, Clone)]
pub struct Event {
  pub seq: i64,
  pub user: bool,
  pub complete: bool,
  pub ids: Vec<String>,
  pub text: String,
}
pub fn history(v: &V, sid: &str) -> Result<(i64, Vec<Event>), String> {
  let r = inner(v)?;
  if [
    v,
    v.get("result").unwrap_or(&V::Null),
    v.get("data").unwrap_or(&V::Null),
    r,
  ]
  .into_iter()
  .any(|o| !same_session(o, sid))
  {
    return Err("历史会话标识不符".into());
  }
  let arr = r
    .get("chat_events")
    .or_else(|| r.get("messages"))
    .or_else(|| r.get("items"))
    .unwrap_or(r)
    .as_array()
    .ok_or("未识别会话历史")?;
  let mut high = 0;
  let mut out = BTreeMap::new();
  for row in arr {
    let Some(seq) = row.get("seq").and_then(V::as_i64).filter(|n| *n > 0) else {
      continue;
    };
    if !same_session(row, sid) {
      continue;
    }
    high = high.max(seq);
    let payload = row.get("payload").unwrap_or(row);
    let f = |k: &str| strf(row, k).or_else(|| strf(payload, k));
    if ["stream_lane", "transcript_surface"]
      .iter()
      .any(|k| f(k) == Some("subagent"))
    {
      continue;
    }
    let ev = f("event").or_else(|| f("event_name"));
    let role = f("role");
    let user = match (ev, role) {
      (Some("message.user"), None | Some("user")) | (None | Some("message"), Some("user")) => true,
      (Some("message.assistant"), None | Some("assistant"))
      | (None | Some("message"), Some("assistant")) => false,
      _ => continue,
    };
    let statuses: Vec<_> = [row, payload]
      .into_iter()
      .filter_map(|o| o.get("status"))
      .collect();
    // A real assistant message_id and positively terminal state are required. Keep a
    // new incomplete frame as a barrier, never as a trigger or credential-bearing action.
    let terminal = (user || !statuses.is_empty())
      && statuses.iter().all(|v| {
        v.as_str().is_some_and(|s| {
          matches!(
            s.to_ascii_lowercase().as_str(),
            "sent"
              | "done"
              | "completed"
              | "complete"
              | "final"
              | "delivered"
              | "finished"
              | "success"
          )
        })
      });
    let mids: Vec<_> = [row, payload]
      .into_iter()
      .filter_map(|o| o.get("message_id"))
      .collect();
    let canonical = mids
      .first()
      .and_then(|v| v.as_str())
      .filter(|id| valid_id(id) && mids.iter().all(|v| v.as_str() == Some(id)));
    let mut ids: Vec<String> = [
      "message_id",
      "id",
      "node_id",
      "client_node_id",
      "request_id",
    ]
    .into_iter()
    .filter_map(f)
    .filter(|s| valid_id(s))
    .map(str::to_string)
    .collect();
    if user {
      for path in [
        "/metadata/node_id",
        "/metadata/client_node_id",
        "/chat_context/device_id",
      ] {
        for v in [row, payload] {
          if let Some(id) = v.pointer(path).and_then(V::as_str).filter(|s| valid_id(s)) {
            if !ids.iter().any(|s| s == id) {
              ids.push(id.into());
            }
          }
        }
      }
    }
    let ids = if user {
      ids
    } else {
      canonical.map(|s| vec![s.to_string()]).unwrap_or_default()
    };
    let complete = terminal && !ids.is_empty();
    let val = ["display_text", "content", "text"]
      .into_iter()
      .find_map(|k| payload.get(k).or_else(|| row.get(k)));
    let text = val
      .and_then(|v| {
        v.as_str().map(str::to_string).or_else(|| {
          Some(
            v.as_array()?
              .iter()
              .filter_map(|b| {
                if matches!(strf(b, "type"), Some("text" | "output_text" | "input_text")) {
                  strf(b, "text")
                } else {
                  None
                }
              })
              .collect::<Vec<_>>()
              .join("\n"),
          )
        })
      })
      .unwrap_or_default();
    {
      let complete = complete && !text.trim().is_empty();
      out.insert(
        seq,
        Event {
          seq,
          user,
          complete,
          ids,
          text,
        },
      );
    }
  }
  if !arr.is_empty() && high == 0 {
    return Err("历史中没有可定位的会话序号".into());
  }
  Ok((high, out.into_values().collect()))
}
#[derive(Debug, Clone)]
pub struct Card {
  pub id: String,
  pub sid: String,
  pub host: String,
  pub revision: i64,
}
fn site(raw: &V) -> Option<Card> {
  let a = raw.get("approval").filter(|v| v.is_object()).unwrap_or(raw);
  let vals = [
    a,
    raw,
    a.get("metadata").unwrap_or(&V::Null),
    a.get("context").unwrap_or(&V::Null),
    a.get("destination")
      .filter(|v| v.is_object())
      .unwrap_or(&V::Null),
    a.get("request")
      .filter(|v| v.is_object())
      .unwrap_or(&V::Null),
    raw.get("context").unwrap_or(&V::Null),
    raw.get("metadata").unwrap_or(&V::Null),
    raw
      .get("request")
      .filter(|v| v.is_object())
      .unwrap_or(&V::Null),
  ];
  let state = strf(a, "status").or_else(|| strf(raw, "status"))?;
  if !matches!(state, "pending" | "requested" | "waiting")
    || strf(raw, "status").is_some_and(|s| s != state)
  {
    return None;
  }
  let typ = strf(a, "approval_type").or_else(|| strf(a, "type"))?;
  if !matches!(typ, "egress" | "egress_approval" | "network_egress") {
    return None;
  }
  for obj in vals {
    if [
      "credential_selection_required",
      "credentialSelectionRequired",
      "requires_vault_preapproval",
      "vault_preapproval",
      "payment",
      "order",
      "amount",
      "amount_cents",
      "connector_slug",
      "credential_options",
      "input_mode",
    ]
    .iter()
    .any(|k| {
      obj
        .get(*k)
        .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false))
    }) {
      return None;
    }
    for k in ["tool_name", "action_type"] {
      if strf(obj, k).is_some_and(|s| {
        !matches!(
          s,
          "egress" | "network_egress" | "egress_approval" | "https" | "tls"
        )
      }) {
        return None;
      }
    }
  }
  // Malformed or contradictory structured information is not positive evidence.
  for obj in vals {
    for k in ["approval_type", "type"] {
      if obj.get(k).is_some_and(|t| {
        !t.as_str()
          .is_some_and(|s| matches!(s, "egress" | "egress_approval" | "network_egress"))
      }) {
        return None;
      }
    }
    if [
      "purchase",
      "payment_intent",
      "order_id",
      "checkout",
      "credential",
      "credentials",
      "requires_payment",
      "space_reader_grant_eligible",
    ]
    .iter()
    .any(|k| {
      obj
        .get(*k)
        .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false))
    }) {
      return None;
    }
  }
  // A TLS connection by itself doesn't tell us what action is being authorized.
  // Never infer a read from a missing method or a hostname or from page text.
  let methods: Vec<_> = vals
    .iter()
    .flat_map(|o| {
      ["method", "http_method"]
        .into_iter()
        .filter_map(move |k| o.get(k))
    })
    .collect();
  let method = methods.first()?.as_str()?;
  if !matches!(method, "GET" | "HEAD") || methods.iter().any(|v| v.as_str() != Some(method)) {
    return None;
  }
  let owners: Vec<_> = vals.into_iter().flat_map(own_fields).collect();
  let sid = *owners.first()?;
  // Only direct ownership is affirmative. A conflicting parent/root is ambiguous for
  // authorization and must stay manual even though it may be legitimate hierarchy.
  let others = vals.iter().flat_map(|o| {
    [
      "root_session_id",
      "parent_session_id",
      "rootSessionId",
      "parentSessionId",
    ]
    .into_iter()
    .filter_map(move |k| o.get(k))
  });
  if !valid_id(sid)
    || owners.iter().any(|s| *s != sid)
    || others.into_iter().any(|v| v.as_str() != Some(sid))
  {
    return None;
  }
  let hosts: Vec<_> = vals
    .into_iter()
    .flat_map(|o| {
      [
        "destination_domain",
        "domain",
        "host",
        "hostname",
        "destination",
      ]
      .into_iter()
      .filter_map(move |k| o.get(k))
    })
    .map(|v| {
      let raw = v.as_str().or_else(|| strf(v, "host"))?.to_ascii_lowercase();
      if valid_host(&raw) {
        Some(raw)
      } else {
        None
      }
    })
    .collect::<Option<Vec<_>>>()?;
  let host = hosts.first()?;
  if hosts.iter().any(|h| h != host) {
    return None;
  }
  let urls: Vec<_> = vals.into_iter().filter_map(|o| o.get("url")).collect();
  let first = urls.first()?.as_str()?;
  for u in urls {
    if u.as_str() != Some(first) {
      return None;
    }
    let u = url::Url::parse(u.as_str()?).ok()?;
    if u.scheme() != "https"
      || u.host_str() != Some(host)
      || u.port_or_known_default() != Some(443)
      || !u.username().is_empty()
      || u.password().is_some()
    {
      return None;
    }
  }
  let opts = a
    .get("decision_options")
    .or_else(|| a.pointer("/server_presentation/decision_options"))
    .or_else(|| a.get("allowed_decisions"))?
    .as_array()?;
  if !opts
    .iter()
    .any(|o| o.as_str().or_else(|| strf(o, "kind")) == Some("allow_once"))
  {
    return None;
  }
  let id = strf(a, "approval_id").or_else(|| strf(a, "id"))?;
  if !valid_id(id)
    || [a, raw]
      .into_iter()
      .filter_map(|x| x.get("approval_id"))
      .any(|v| v.as_str() != Some(id))
  {
    return None;
  }
  let revision = a
    .get("message_revision")
    .or_else(|| a.get("expected_message_revision"))?
    .as_i64()?;
  if [a, raw]
    .into_iter()
    .flat_map(|o| {
      ["message_revision", "expected_message_revision"]
        .into_iter()
        .filter_map(move |k| o.get(k))
    })
    .any(|v| v.as_i64() != Some(revision))
  {
    return None;
  }
  (revision >= 0).then(|| Card {
    id: id.into(),
    sid: sid.into(),
    host: host.clone(),
    revision,
  })
}
pub struct Snapshot {
  pub seen: HashSet<String>,
  pub eligible: HashMap<String, Card>,
}
pub fn cards(v: &V) -> Result<Snapshot, String> {
  let r = inner(v)?;
  let arr = ["pending_approvals", "pending", "approvals", "items"]
    .into_iter()
    .find_map(|k| r.get(k))
    .unwrap_or(r)
    .as_array()
    .ok_or("未识别审批列表")?;
  let mut out = HashMap::new();
  let mut duplicates = HashSet::new();
  let mut seen = HashSet::new();
  for raw in arr {
    let a = raw.get("approval").filter(|v| v.is_object()).unwrap_or(raw);
    if let Some(id) = strf(a, "approval_id")
      .or_else(|| strf(a, "id"))
      .filter(|s| valid_id(s))
    {
      if !seen.insert(id.to_string()) {
        duplicates.insert(id.to_string());
      }
    }
    if let Some(c) = site(raw) {
      out.insert(c.id.clone(), c);
    }
  }
  for id in duplicates {
    out.remove(&id);
  }
  Ok(Snapshot {
    seen,
    eligible: out,
  })
}
#[derive(Default)]
pub struct Cursor {
  pub seq: Option<i64>,
  pending: Option<(i64, String)>,
  pub card_ids: Option<HashSet<String>>,
}
impl Cursor {
  pub fn advance(&mut self, max: i64, rows: Vec<Event>) -> Vec<Event> {
    if self.seq.is_some_and(|n| max < n) {
      return vec![];
    }
    let Some(old) = self.seq.replace(max) else {
      self.pending = None;
      return vec![];
    };
    let mut out = vec![];
    for e in rows {
      let key = e.ids.first().map(|id| (e.seq, id.clone()));
      if e.seq > old {
        self.pending = if !e.complete && !e.user { key } else { None };
        out.push(e);
      } else if e.complete && self.pending.is_some() && self.pending == key {
        self.pending = None;
        out.push(e);
      }
    }
    out
  }
  pub fn new_cards(&mut self, snap: &Snapshot, sid: &str) -> Vec<Card> {
    let Some(seen) = &mut self.card_ids else {
      self.card_ids = Some(snap.seen.clone());
      return vec![];
    };
    let res = snap
      .eligible
      .values()
      .filter(|c| c.sid == sid && !seen.contains(&c.id))
      .cloned()
      .collect();
    seen.extend(snap.seen.iter().cloned());
    res
  }
}
