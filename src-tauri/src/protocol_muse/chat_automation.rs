//! Thin adapter around the manager's existing transport. Never creates sessions.
use super::*;
use crate::chat_rule_events::{self, Card, Event, Session};

pub(crate) struct Client(MuseNoiseConn);
impl Client {
  pub async fn open(proxy: Option<&url::Url>, cookie: &str) -> Result<Self, String> {
    if cookie.trim().is_empty() {
      return Err("账号未登录".into());
    }
    let c = build_protocol_http_client(proxy, 25)?;
    match connect_muse_noise(&c, proxy, cookie).await {
      ProtocolOutcome::Ok(conn) => Ok(Self(conn)),
      _ => Err("无法连接该账号的 Muse 协议通道".into()),
    }
  }
  // This client polls history instead of subscribing to streaming content.
  // unary_json may have buffered frames of an earlier /chat/stream while
  // awaiting the current response. They are not a source of rule events and
  // must not accumulate on a reused connection.
  fn discard_unneeded_stream_state(&mut self) {
    self.0.queued_sub_lines.clear();
    self.0.stream_line_bufs.clear();
    self.0.ended_stream_ids.clear();
    self.0.stream_errors.clear();
  }
  async fn get(&mut self, service: u64, path: &str) -> Result<Value, String> {
    let result = self
      .0
      .unary_json(service, "GET", path, &[], Duration::from_secs(10))
      .await;
    self.discard_unneeded_stream_state();
    let (status, json) = result.map_err(|_| "协议读取失败")?;
    if !(200..300).contains(&status) {
      return Err(format!("Muse 返回 HTTP {status}"));
    }
    Ok(json)
  }
  pub async fn sessions(&mut self) -> Result<Vec<Session>, String> {
    chat_rule_events::sessions(&self.get(SERVICE_DAEMON, "/api/session/list").await?)
  }
  pub async fn history(&mut self, sid: &str) -> Result<(i64, Vec<Event>), String> {
    let path = muse_history_path_with_limit(Some(sid), 64);
    chat_rule_events::history(&self.get(SERVICE_DAEMON, &path).await?, sid)
  }
  pub async fn cards(&mut self) -> Result<chat_rule_events::Snapshot, String> {
    chat_rule_events::cards(&self.get(SERVICE_SENTINEL, "/approvals").await?)
  }
  pub async fn approve(&mut self, c: &Card) -> Result<(), String> {
    // Do not use the legacy helper which retries conflict by dropping the revision.
    let result = self
      .0
      .decide_approval_wire(
        &c.id,
        "allow_once",
        Some(c.revision),
        None,
        Duration::from_secs(8),
      )
      .await;
    self.discard_unneeded_stream_state();
    let (st, val) = result.map_err(|_| "审批结果不确定，不会重试")?;
    if !(200..300).contains(&st) || unwrap_muse_api_result(&val).is_err() {
      return Err(format!("审批未确认（HTTP {st}），请手动检查"));
    }
    Ok(())
  }
  pub async fn reply(&mut self, sid: &str, node: &str, text: &str) -> Result<(), String> {
    let body=serde_json::json!({"session_id":sid,"node_id":node,"items":[{"type":"text","text":text}],"capabilities":{}}).to_string();
    let stream = self.0.alloc_stream_id();
    self
      .0
      .send_request_with_id(
        stream,
        SERVICE_DAEMON,
        "POST",
        "/chat/stream",
        body.as_bytes(),
      )
      .await
      .map_err(|_| "回复结果不确定，不会重发")?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
      match self.0.read_next_event(left).await {
        Ok(MuseStreamEvent::Response {
          stream_id, status, ..
        }) if stream_id == stream => {
          return if (200..300).contains(&status) {
            Ok(())
          } else {
            Err(format!("回复未被接受（HTTP {status}）"))
          };
        }
        Ok(MuseStreamEvent::Reset { stream_id, .. }) if stream_id == stream => {
          return Err("回复通道已关闭；不重发".into())
        }
        Ok(_) => (),
        Err(_) => break,
      }
    }
    Err("回复结果不确定，不会重发".into())
  }
}
