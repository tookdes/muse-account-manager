//! Identify native pending approval requests with concrete read-only action evidence.
//! A button label or ordinary message is never authority to send an approval.
use crate::chat_rules::{valid_host, valid_id};
use serde_json::Value as V;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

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
  let r = present(v, "result").unwrap_or(v);
  if r.get("ok").and_then(V::as_bool) == Some(false) {
    return Err("Muse 返回失败".into());
  }
  Ok(present(r, "data").unwrap_or(r))
}
// Wire aliases may be present with an explicit null. Null supplies no evidence;
// every non-null value must still be checked by the caller.
fn present<'a>(v: &'a V, k: &str) -> Option<&'a V> {
  v.get(k).filter(|x| !x.is_null())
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
fn own_fields<'a>(obj: &'a V) -> impl Iterator<Item = &'a V> {
  [
    "session_id",
    "sessionId",
    "conversation_id",
    "conversationId",
  ]
  .into_iter()
  .filter_map(move |k| present(obj, k))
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
    .all(|k| present(obj, k).is_none_or(|v| v.as_str() == Some(sid)))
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
  let arr = present(r, "chat_events")
    .or_else(|| present(r, "messages"))
    .or_else(|| present(r, "items"))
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
    let payload = present(row, "payload").unwrap_or(row);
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
      .filter_map(|o| present(o, "status"))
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
      .filter_map(|o| present(o, "message_id"))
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
      .find_map(|k| present(payload, k).or_else(|| present(row, k)));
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
  pub decision: String,
  pub revision: Option<i64>,
  /// Present only for the old, strictly identified read-only HTTPS site grant.
  pub legacy_site_host: Option<String>,
}
fn approval_id(raw: &V) -> Option<&str> {
  let a = raw.get("approval").filter(|v| v.is_object()).unwrap_or(raw);
  let first = present(a, "approval_id")
    .or_else(|| present(a, "approvalId"))
    .or_else(|| present(a, "id"))?
    .as_str()?;
  let ids = [a, raw].into_iter().flat_map(|o| {
    ["approval_id", "approvalId"]
      .into_iter()
      .filter_map(move |k| present(o, k))
  });
  if !valid_id(first) || ids.into_iter().any(|v| v.as_str() != Some(first)) {
    return None;
  }
  Some(first)
}
fn legacy_site(raw: &V) -> Option<String> {
  if !raw.is_object() || present(raw, "approval").is_some_and(|v| !v.is_object()) {
    return None;
  }
  let a = present(raw, "approval").unwrap_or(raw);
  for obj in [a, raw] {
    if ["metadata", "context", "request", "server_presentation"]
      .into_iter()
      .any(|k| present(obj, k).is_some_and(|v| !v.is_object()))
      || present(obj, "destination").is_some_and(|v| !v.is_object() && !v.is_string())
    {
      return None;
    }
  }
  let nested = [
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
      .get("destination")
      .filter(|v| v.is_object())
      .unwrap_or(&V::Null),
    raw
      .get("request")
      .filter(|v| v.is_object())
      .unwrap_or(&V::Null),
  ];
  let vals: Vec<&V> = [a, raw].into_iter().chain(nested).collect();
  let states: Vec<_> = [a, raw]
    .into_iter()
    .filter_map(|o| present(o, "status"))
    .collect();
  let state = states.first()?.as_str()?;
  if !matches!(state, "pending" | "requested" | "waiting")
    || states.iter().any(|s| s.as_str() != Some(state))
  {
    return None;
  }
  let egress = |s: &str| matches!(s, "egress" | "egress_approval" | "network_egress");
  let wrapper = |s: &str| {
    matches!(
      s,
      "approval" | "permission" | "approval_request" | "permission_request"
    )
  };
  // Only the real approval object supplies type authority. Wrapper / destination
  // / request types describe their own objects, not the action being approved.
  let typ = present(a, "approval_type")
    .or_else(|| present(a, "type"))?
    .as_str()?;
  if !egress(typ) {
    return None;
  }
  for obj in [a, raw] {
    if present(obj, "approval_type").is_some_and(|v| !v.as_str().is_some_and(egress))
      || present(obj, "type").is_some_and(|v| !v.as_str().is_some_and(|s| egress(s) || wrapper(s)))
    {
      return None;
    }
  }
  for obj in nested {
    if present(obj, "approval_type").is_some_and(|v| !v.as_str().is_some_and(egress))
      || present(obj, "type").is_some_and(|v| {
        !v.as_str().is_some_and(|s| {
          egress(s)
            || wrapper(s)
            || matches!(s, "domain" | "hostname" | "url" | "http" | "https" | "tls")
        })
      })
    {
      return None;
    }
  }
  for obj in &vals {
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
      if present(obj, k).is_some_and(|v| {
        !v.as_str().is_some_and(|s| {
          matches!(
            s,
            "egress" | "network_egress" | "egress_approval" | "https" | "tls"
          )
        })
      }) {
        return None;
      }
    }
  }
  // Malformed or contradictory structured information is not positive evidence.
  for obj in &vals {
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
        .filter_map(move |k| present(o, k))
    })
    .collect();
  let method = methods.first()?.as_str()?;
  if !matches!(method, "GET" | "HEAD") || methods.iter().any(|v| v.as_str() != Some(method)) {
    return None;
  }
  let owners: Vec<_> = vals.iter().copied().flat_map(own_fields).collect();
  let sid = owners.first()?.as_str()?;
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
    .filter_map(move |k| present(o, k))
  });
  if !valid_id(sid)
    || owners.iter().any(|s| s.as_str() != Some(sid))
    || others.into_iter().any(|v| v.as_str() != Some(sid))
  {
    return None;
  }
  let hosts: Vec<_> = vals
    .iter()
    .copied()
    .flat_map(|o| {
      [
        "destination_domain",
        "domain",
        "host",
        "hostname",
        "destination",
      ]
      .into_iter()
      .filter_map(move |k| present(o, k))
    })
    .map(|v| {
      let inner = ["host", "hostname", "domain", "destination_domain"]
        .into_iter()
        .filter_map(|k| present(v, k))
        .collect::<Vec<_>>();
      let raw = v
        .as_str()
        .or_else(|| inner.first().and_then(|x| x.as_str()))?
        .to_ascii_lowercase();
      if valid_host(&raw)
        && inner
          .iter()
          .all(|x| x.as_str().is_some_and(|h| h.eq_ignore_ascii_case(&raw)))
      {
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
  let urls: Vec<_> = vals.iter().filter_map(|o| present(o, "url")).collect();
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
  fn options(v: &V) -> impl Iterator<Item = &V> {
    [
      present(v, "decision_options"),
      v.pointer("/server_presentation/decision_options")
        .filter(|x| !x.is_null()),
      present(v, "allowed_decisions"),
    ]
    .into_iter()
    .flatten()
  }
  fn allows_once(v: &V) -> bool {
    let Some(arr) = v.as_array() else {
      return false;
    };
    let mut once = false;
    for opt in arr.iter().filter(|x| !x.is_null()) {
      let code = if let Some(s) = opt.as_str() {
        s
      } else if opt.is_object() {
        let keys = ["kind", "decision", "value"]
          .into_iter()
          .filter_map(|k| present(opt, k))
          .collect::<Vec<_>>();
        let Some(s) = keys.first().and_then(|v| v.as_str()) else {
          return false;
        };
        if keys.iter().any(|v| v.as_str() != Some(s)) {
          return false;
        }
        s
      } else {
        return false;
      };
      if code.trim().is_empty() {
        return false;
      }
      once |= code == "allow_once";
    }
    once
  }
  // The primary approval must explicitly allow once; declarations on a
  // wrapper cannot substitute and may only corroborate it.
  let primary_options = options(a).collect::<Vec<_>>();
  if primary_options.is_empty()
    || primary_options
      .into_iter()
      .chain(options(raw))
      .any(|v| !allows_once(v))
  {
    return None;
  }
  let id = approval_id(raw)?;
  let revisions = [a, raw]
    .into_iter()
    .flat_map(|o| {
      ["message_revision", "expected_message_revision"]
        .into_iter()
        .filter_map(move |k| present(o, k))
    })
    .collect::<Vec<_>>();
  let revision = revisions.first()?.as_i64()?;
  if revisions.iter().any(|v| v.as_i64() != Some(revision)) {
    return None;
  }
  let _ = id;
  (revision >= 0).then(|| host.clone())
}
fn affirmative(code: &str) -> Option<&'static str> {
  match code.trim().to_ascii_lowercase().as_str() {
    "allow_once" | "approve_once" | "allow_this_time" | "approve" => Some("allow_once"),
    "allow" => Some("allow"),
    _ => None,
  }
}
fn option_codes(v: &V) -> Option<HashSet<&'static str>> {
  let mut out = HashSet::new();
  for opt in v.as_array()?.iter().filter(|v| !v.is_null()) {
    let code = if let Some(code) = opt.as_str() {
      code
    } else {
      if !opt.is_object() {
        return None;
      }
      let fields = ["kind", "decision", "value"]
        .into_iter()
        .filter_map(|k| present(opt, k))
        .collect::<Vec<_>>();
      let code = fields
        .first()
        .copied()
        .or_else(|| present(opt, "id"))?
        .as_str()?;
      if fields.iter().any(|x| x.as_str() != Some(code)) {
        return None;
      }
      if affirmative(code).is_some()
        && [
          "destructive",
          "requires_input",
          "credential_selection_required",
          "secretId",
          "secret_id",
          "password",
          "input_mode",
        ]
        .into_iter()
        .any(|k| present(opt, k).is_some_and(|v| v.as_bool() != Some(false)))
      {
        continue;
      }
      code
    };
    if let Some(c) = affirmative(code) {
      out.insert(c);
    }
  }
  Some(out)
}
fn all_options(v: &V) -> impl Iterator<Item = &V> {
  [
    "decision_options",
    "allowed_decisions",
    "available_decisions",
    "actions",
  ]
  .into_iter()
  .filter_map(|k| present(v, k))
  .chain(
    v.pointer("/server_presentation/decision_options")
      .filter(|x| !x.is_null()),
  )
}
// Negative evidence can only disqualify, never authorize. Transactions,
// sharing/credential requests and irreversible mutations need human review.
fn sensitive_or_mutating(v: &V) -> bool {
  if [
    "credential_selection_required",
    "credentialSelectionRequired",
    "requires_vault_preapproval",
    "vault_preapproval",
    "credential_options",
    "credential",
    "credentials",
    "secretId",
    "secret_id",
    "password",
    "payment_credentials",
    "requires_password",
    "requires_input",
    "input_placeholder",
    "card_number",
    "card_security_code",
    "cvc",
    "cvv",
    "requires_user_input",
    "input_fields",
    "payment",
    "purchase",
    "order",
    "amount",
    "amount_cents",
    "checkout",
    "payment_intent",
    "order_id",
    "command",
    "sql",
    "mutation",
    "destructive",
    "connector_slug",
    "requires_payment",
  ]
  .into_iter()
  .any(|k| present(v, k).is_some_and(|x| x.as_bool() != Some(false)))
  {
    return true;
  }
  if present(v, "input_mode")
    .is_some_and(|m| !matches!(m.as_str(), Some("none" | "confirmation" | "confirm")))
  {
    return true;
  }
  let sensitive = [
    "credential",
    "password",
    "secretid",
    "secret id",
    "cardfill",
    "card fill",
    "credit card",
    "card number",
    "payment",
    "purchase",
    "checkout",
    "order",
    "transfer money",
    "billing",
    "charge",
    "subscribe",
    "gambling",
    "sportsbook",
    "betting",
    "wager",
    "securities",
    "stock order",
    "prescription",
    "delete",
    "remove",
    "overwrite",
    "write",
    "upload",
    "share information",
    "send email",
    "logout",
    "处方药",
    "证券",
    "股票交易",
    "赌博",
    "投注",
    "下注",
    "密码",
    "银行卡",
    "信用卡",
    "验证码",
    "付款",
    "支付",
    "购买",
    "下单",
    "订单",
    "转账",
    "充值",
    "订阅",
    "删除",
    "覆盖",
    "上传",
    "发送",
    "注销",
  ];
  [
    "approval_type",
    "type",
    "tool_name",
    "action_type",
    "title",
    "summary",
    "description",
    "reason",
  ]
  .into_iter()
  .filter_map(|k| strf(v, k))
  .any(|x| {
    let normalized = x.to_ascii_lowercase().replace('_', " ").replace('-', " ");
    sensitive.iter().any(|term| normalized.contains(term))
  })
}
// Positive allowlist of user-opted-in routine read operations; generic
// tool_consent / a confirm label alone is not a concrete action scope.
fn read_only_tool(objects: &[&V]) -> bool {
  let read_kind = |s: &str| {
    matches!(
      s,
      "read_file"
        | "list_files"
        | "list_directory"
        | "search_files"
        | "read_workspace"
        | "read_workspace_file"
        | "list_workspace"
        | "search_workspace"
        | "fetch_tool_schema"
        | "get_tool_schema"
        | "read_tool_schema"
        | "list_tools"
        | "web_search"
        | "search_web"
        | "read_url"
        | "http_get"
        | "http_head"
    )
  };
  let generic = |s: &str| {
    matches!(
      s,
      "tool_consent"
        | "tool_permission"
        | "tool_approval"
        | "permission"
        | "approval"
        | "approval_request"
        | "permission_request"
        | "tool"
    )
  };
  let mut positive = false;
  for obj in objects {
    for k in ["approval_type", "tool_name", "action_type"] {
      if let Some(v) = present(obj, k) {
        let Some(name) = v.as_str() else { return false };
        if read_kind(name) {
          positive = true;
        } else if !generic(name) {
          return false;
        }
      }
    }
    for k in ["method", "http_method"] {
      if present(obj, k).is_some_and(|v| !matches!(v.as_str(), Some("GET" | "HEAD"))) {
        return false;
      }
    }
  }
  positive
}
fn routine_card(raw: &V, pending_list: bool) -> Option<Card> {
  if !raw.is_object() || present(raw, "approval").is_some_and(|v| !v.is_object()) {
    return None;
  }
  let item = present(raw, "approval").unwrap_or(raw);
  let mut objects = vec![item, raw];
  for obj in [item, raw] {
    for k in [
      "metadata",
      "context",
      "source",
      "payload",
      "request",
      "server_presentation",
      "display",
    ] {
      if let Some(v) = present(obj, k) {
        if !v.is_object() {
          return None;
        }
        objects.push(v);
      }
    }
    if let Some(v) = present(obj, "destination") {
      if v.is_object() {
        objects.push(v)
      } else if !v.is_string() {
        return None;
      }
    }
  }
  // Legacy site grants are already verified HTTPS GET/HEAD with exact host.
  // Other native approvals must explicitly name a routine read-only operation.
  let legacy_site_host = legacy_site(raw);
  if objects.iter().any(|v| sensitive_or_mutating(v)) {
    return None;
  }
  if legacy_site_host.is_none() && !read_only_tool(&objects) {
    return None;
  }
  let id = approval_id(raw)?;
  let states = [item, raw]
    .into_iter()
    .filter_map(|v| present(v, "status"))
    .collect::<Vec<_>>();
  if states.is_empty() && !pending_list {
    return None;
  }
  if !states.is_empty() {
    let st = states.first()?.as_str()?.trim().to_ascii_lowercase();
    if !matches!(
      st.as_str(),
      "pending" | "requested" | "waiting" | "waiting_approval" | "awaiting_approval"
    ) || states.iter().any(|v| {
      !v.as_str()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case(&st))
    }) {
      return None;
    }
  }
  let owners = objects
    .iter()
    .copied()
    .flat_map(own_fields)
    .collect::<Vec<_>>();
  let sid = owners.first()?.as_str()?;
  if !valid_id(sid) || owners.iter().any(|v| v.as_str() != Some(sid)) {
    return None;
  }
  if objects
    .iter()
    .flat_map(|v| {
      [
        "parent_session_id",
        "root_session_id",
        "parentSessionId",
        "rootSessionId",
      ]
      .into_iter()
      .filter_map(move |k| present(v, k))
    })
    .any(|v| v.as_str() != Some(sid))
  {
    return None;
  }
  let primary = all_options(item)
    .map(option_codes)
    .collect::<Option<Vec<_>>>()?;
  if primary.is_empty() || primary.iter().any(|options| options.is_empty()) {
    return None;
  }
  let outer = all_options(raw)
    .map(option_codes)
    .collect::<Option<Vec<_>>>()?;
  if outer.iter().any(|options| options.is_empty()) {
    return None;
  }
  let choice = ["allow_once", "allow"]
    .into_iter()
    .find(|kind| primary.iter().chain(outer.iter()).all(|o| o.contains(kind)))?;
  let revs = [item, raw]
    .into_iter()
    .flat_map(|v| {
      ["message_revision", "expected_message_revision"]
        .into_iter()
        .filter_map(move |k| present(v, k))
    })
    .collect::<Vec<_>>();
  let revision = if revs.is_empty() {
    None
  } else {
    let n = revs.first()?.as_i64()?;
    if n < 0 || revs.iter().any(|v| v.as_i64() != Some(n)) {
      return None;
    }
    Some(n)
  };
  Some(Card {
    id: id.into(),
    sid: sid.into(),
    decision: choice.into(),
    revision,
    legacy_site_host,
  })
}
// No card IDs, text, URLs, amounts other than zero/nonzero markers, merchant
// names, session IDs or credentials leave this decoder. Shape is local only.
fn redacted_shape(raw: &V) -> String {
  fn walk(v: &V, path: &str, depth: u8, out: &mut Vec<String>) {
    if depth > 5 || out.len() >= 80 {
      return;
    }
    let Some(obj) = v.as_object() else { return };
    for (key, value) in obj {
      if out.len() >= 80 {
        break;
      }
      let lower = key.to_ascii_lowercase();
      let known = [
        "approval",
        "metadata",
        "context",
        "source",
        "payload",
        "data",
        "request",
        "display",
        "server_presentation",
        "order",
        "payment",
        "checkout",
        "transaction",
        "pricing",
        "price",
        "total",
        "amount",
        "fees",
        "merchant",
        "seller",
        "recipient",
      ];
      let relevant = known.contains(&lower.as_str())
        || [
          "amount",
          "total",
          "fee",
          "currency",
          "price",
          "pay",
          "order",
          "merchant",
          "seller",
          "recipient",
          "action_type",
          "approval_type",
          "status",
          "decision",
          "scope",
          "type",
          "input_mode",
        ]
        .into_iter()
        .any(|part| lower.contains(part));
      if !relevant
        || key.len() > 48
        || !key
          .bytes()
          .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
      {
        continue;
      }
      let new = if path.is_empty() {
        key.clone()
      } else {
        format!("{path}.{key}")
      };
      let value_shape = match value {
        V::Null => "null".into(),
        V::Bool(b) => format!("bool:{b}"),
        V::Number(n) => {
          if n.as_f64() == Some(0.0) {
            "number:zero".into()
          } else {
            "number:nonzero".into()
          }
        }
        V::String(s)
          if lower.contains("currency")
            && s.len() == 3
            && s.bytes().all(|b| b.is_ascii_uppercase()) =>
        {
          format!("currency:{s}")
        }
        V::String(s)
          if ["approval_type", "action_type", "status", "type"].contains(&lower.as_str())
            && s.len() <= 40
            && s.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_') =>
        {
          format!("enum:{s}")
        }
        V::String(s)
          if ["amount", "total", "fee", "price"]
            .into_iter()
            .any(|k| lower.contains(k))
            && s.trim().parse::<f64>().is_ok() =>
        {
          if s.trim().parse::<f64>().ok() == Some(0.0) {
            "numeric-string:zero".into()
          } else {
            "numeric-string:nonzero".into()
          }
        }
        V::String(_) => "string".into(),
        V::Array(a) => {
          if lower.contains("decision") || lower == "actions" {
            let codes = a
              .iter()
              .filter_map(|o| {
                o.as_str()
                  .or_else(|| strf(o, "kind"))
                  .or_else(|| strf(o, "decision"))
              })
              .filter(|s| {
                matches!(
                  *s,
                  "allow_once"
                    | "allow"
                    | "approve"
                    | "approve_once"
                    | "deny"
                    | "allow_always"
                    | "allow_session"
                    | "deny_always"
                )
              })
              .collect::<Vec<_>>();
            format!("array:{}", codes.join(","))
          } else {
            format!("array(len={})", a.len())
          }
        }
        V::Object(_) => "object".into(),
      };
      out.push(format!("{new}={value_shape}"));
      if value.is_object() {
        walk(value, &new, depth + 1, out)
      }
    }
  }
  let mut out = Vec::new();
  walk(raw, "", 0, &mut out);
  if out.is_empty() {
    "无可报告的结构化字段".into()
  } else {
    out.join("; ")
  }
}
pub struct Snapshot {
  pub seen: HashSet<String>,
  pub eligible: HashMap<String, Card>,
  pub pending_count: usize,
  pub manual_count: usize,
  pub manual_shapes: Vec<String>,
}
pub fn cards(v: &V) -> Result<Snapshot, String> {
  let r = inner(v)?;
  let list_key = ["pending_approvals", "pending", "approvals", "items"]
    .into_iter()
    .find(|k| present(r, k).is_some());
  let pending_list = r.is_array() || matches!(list_key, Some("pending_approvals" | "pending"));
  let arr = list_key
    .and_then(|k| present(r, k))
    .unwrap_or(r)
    .as_array()
    .ok_or("未识别审批列表")?;
  let mut out = HashMap::new();
  let mut duplicates = HashSet::new();
  let mut seen = HashSet::new();
  let mut manual_shapes = Vec::new();
  for raw in arr {
    // Even an ambiguous card's plausible IDs are remembered. A later
    // representation must not transform a preexisting card into a new request.
    let a = raw.get("approval").filter(|v| v.is_object()).unwrap_or(raw);
    let candidates: HashSet<_> = [a, raw]
      .into_iter()
      .flat_map(|o| {
        ["approval_id", "approvalId"]
          .into_iter()
          .filter_map(move |k| strf(o, k))
      })
      .chain(strf(a, "id"))
      .filter(|id| valid_id(id))
      .collect();
    for id in candidates {
      if !seen.insert(id.to_string()) {
        duplicates.insert(id.to_string());
      }
    }
    if let Some(c) = routine_card(raw, pending_list) {
      out.insert(c.id.clone(), c);
    } else if manual_shapes.len() < 8 {
      manual_shapes.push(redacted_shape(raw));
    }
  }
  for id in duplicates {
    out.remove(&id);
  }
  Ok(Snapshot {
    seen,
    pending_count: arr.len(),
    manual_count: arr.len().saturating_sub(out.len()),
    manual_shapes,
    eligible: out,
  })
}
#[derive(Default)]
pub struct Cursor {
  pub seq: Option<i64>,
  pending: Option<(i64, String)>,
  anchor: Option<(i64, String)>,
  gap_since: Option<Instant>,
  last_history: Option<Instant>,
  card_ids: Option<HashSet<String>>,
  card_gap: bool,
}
impl Cursor {
  pub fn history_failed(&mut self) {
    self
      .gap_since
      .get_or_insert_with(|| self.last_history.unwrap_or_else(Instant::now));
  }
  pub fn cards_failed(&mut self) {
    // No sequence to prove continuity. Re-baseline on the next snapshot but
    // retain all IDs observed previously, including temporarily absent cards.
    self.card_gap = true;
  }
  pub fn disconnected(&mut self) {
    self.history_failed();
    self.cards_failed();
  }
  pub fn rebaseline(&mut self) {
    self.seq = None;
    self.pending = None;
    self.anchor = None;
    self.gap_since = None;
    self.last_history = None;
    self.cards_failed();
  }
  pub fn advance(&mut self, max: i64, rows: Vec<Event>) -> Vec<Event> {
    let key = |e: &Event| e.ids.first().map(|id| (e.seq, id.clone()));
    if self
      .last_history
      .is_some_and(|t| t.elapsed() > Duration::from_secs(90))
    {
      self.rebaseline();
    }
    if let Some(since) = self.gap_since.take() {
      let continuity = since.elapsed() <= Duration::from_secs(90)
        && self.seq.is_some_and(|old| {
          old > 0
            && max >= old
            && max - old <= 64
            && (old..=max).all(|seq| rows.iter().any(|e| e.seq == seq))
        })
        && self
          .anchor
          .as_ref()
          .is_some_and(|old| rows.iter().any(|e| key(e).as_ref() == Some(old)));
      if !continuity {
        self.seq = None;
        self.pending = None;
      }
    }
    if self.seq.is_some_and(|n| max < n) {
      return vec![];
    }
    self.last_history = Some(Instant::now());
    self.anchor = rows.iter().find(|e| e.seq == max).and_then(key);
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
    let recovering = std::mem::take(&mut self.card_gap);
    let Some(seen) = &mut self.card_ids else {
      self.card_ids = Some(snap.seen.clone());
      return vec![];
    };
    if recovering {
      seen.extend(snap.seen.iter().cloned());
      return vec![];
    }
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
