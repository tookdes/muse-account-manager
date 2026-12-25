//! Compile the actual protocol adapter with a recording wire and no network.
#![allow(dead_code)]
use muse_chat_rules_tests::chat_rule_events;
use serde_json::{json, Value};
use std::{cell::RefCell, time::Duration};
const SERVICE_DAEMON: u64 = 0;
const SERVICE_SENTINEL: u64 = 1;
enum ProtocolOutcome<T> {
  Ok(T),
  Other,
}
#[derive(Default)]
struct MuseNoiseConn {
  queued_sub_lines: Vec<String>,
  stream_line_bufs: Vec<String>,
  ended_stream_ids: Vec<u64>,
  stream_errors: Vec<String>,
}
enum MuseStreamEvent {
  Response { stream_id: u64, status: u64 },
  Reset { stream_id: u64 },
}
thread_local! {static CALLS:RefCell<Vec<Value>>=const{RefCell::new(vec![])};static STATUS:RefCell<u64>=const{RefCell::new(200)};}
fn record(v: Value) {
  CALLS.with(|c| c.borrow_mut().push(v))
}
fn build_protocol_http_client(_: Option<&url::Url>, _: u64) -> Result<(), String> {
  Ok(())
}
async fn connect_muse_noise(
  _: &(),
  _: Option<&url::Url>,
  _: &str,
) -> ProtocolOutcome<MuseNoiseConn> {
  ProtocolOutcome::Ok(MuseNoiseConn::default())
}
fn muse_history_path_with_limit(s: Option<&str>, l: usize) -> String {
  format!("/chat/history?limit={l}&session_id={}", s.unwrap())
}
fn unwrap_muse_api_result(v: &Value) -> Result<&Value, String> {
  Ok(v)
}
impl MuseNoiseConn {
  fn alloc_stream_id(&mut self) -> u64 {
    7
  }
  async fn unary_json(
    &mut self,
    svc: u64,
    method: &str,
    path: &str,
    _: &[u8],
    _: Duration,
  ) -> Result<(u64, Value), String> {
    record(json!([svc, method, path]));
    Ok((200, json!([])))
  }
  async fn decide_approval_wire(
    &mut self,
    id: &str,
    d: &str,
    rev: Option<i64>,
    scope: Option<&str>,
    _: Duration,
  ) -> Result<(u64, Value), String> {
    record(json!([id, d, rev, scope]));
    Ok((STATUS.with(|s| *s.borrow()), json!({})))
  }
  async fn send_request_with_id(
    &mut self,
    stream: u64,
    svc: u64,
    m: &str,
    path: &str,
    b: &[u8],
  ) -> Result<(), String> {
    record(json!([
      stream,
      svc,
      m,
      path,
      serde_json::from_slice::<Value>(b).unwrap()
    ]));
    Ok(())
  }
  async fn read_next_event(&mut self, _: Duration) -> Result<MuseStreamEvent, String> {
    Ok(MuseStreamEvent::Response {
      stream_id: 7,
      status: 200,
    })
  }
}
#[path = "../../../src-tauri/src/protocol_muse/chat_automation.rs"]
mod adapter;
#[tokio::test]
async fn protocol_chat_scoped_and_no_list_create() {
  let mut c = adapter::Client::open(None, "fake-test-only").await.unwrap();
  c.sessions().await.unwrap();
  c.history("side-B").await.unwrap();
  c.cards().await.unwrap();
  c.reply("side-B", "node", " B ").await.unwrap();
  let r = CALLS.take();
  assert_eq!(r.len(), 4);
  assert_eq!(r[0], json!([0, "GET", "/api/session/list"]));
  assert_eq!(
    r[1],
    json!([0, "GET", "/chat/history?limit=64&session_id=side-B"])
  );
  assert_eq!(r[2], json!([1, "GET", "/approvals"]));
  assert_eq!(
    r[3],
    json!([7,0,"POST","/chat/stream",{"session_id":"side-B","node_id":"node","items":[{"type":"text","text":" B "}],"capabilities":{}}])
  );
}
#[tokio::test]
async fn stale_revision_no_retry_no_permanent_scope() {
  let mut c = adapter::Client::open(None, "fake-test-only").await.unwrap();
  STATUS.set(409);
  assert!(c
    .approve(&chat_rule_events::Card {
      id: "req".into(),
      sid: "chat".into(),
      decision: "allow_once".into(),
      legacy_site_host: Some("shop.example".into()),
      revision: Some(11)
    })
    .await
    .is_err());
  assert_eq!(CALLS.take(), vec![json!(["req", "allow_once", 11, null])]);
}

#[tokio::test]
async fn exact_single_allow_alias_is_sent_without_permanent_scope() {
  let mut c = adapter::Client::open(None, "fake-test").await.unwrap();
  STATUS.set(200);
  c.approve(&chat_rule_events::Card {
    id: "req".into(),
    sid: "side".into(),
    decision: "allow".into(),
    revision: None,
    legacy_site_host: None,
  })
  .await
  .unwrap();
  assert_eq!(CALLS.take(), vec![json!(["req", "allow", null, null])]);
}
