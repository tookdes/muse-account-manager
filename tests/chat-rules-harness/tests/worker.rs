//! Execute the real per-account manager worker with fixture history and a recording adapter.
#![allow(dead_code)]
extern crate self as tauri;
pub mod async_runtime {
  pub use tokio::spawn;
}
pub use muse_chat_rules_tests::{chat_rule_events, chat_rules};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use url::Url;
use uuid::Uuid;
#[derive(Clone)]
pub struct AppHandle;
#[derive(PartialEq)]
enum AuthState {
  Authenticated,
  Other,
}
struct ProviderId;
impl ProviderId {
  fn muse() -> Self {
    Self
  }
  fn is_muse(&self) -> bool {
    true
  }
}
struct Account {
  uuid: String,
  provider_id: ProviderId,
  auth_state: AuthState,
}
struct AccountKey {
  provider_id: ProviderId,
  uuid: String,
}
struct Settings {
  auto_approve: bool,
}
struct Store {
  accounts: Vec<Account>,
  settings: Settings,
}
struct Inner {
  app_data_dir: PathBuf,
  chat_rule_config: chat_rules::Config,
  chat_rule_status: HashMap<String, String>,
  chat_rule_diagnostics: HashMap<String, Vec<String>>,
  chat_rules_error: Option<String>,
  store: Store,
}
struct SessionManager {
  approval_dispatch: std::sync::Mutex<chat_rules::ApprovalDispatch>,
  inner: tokio::sync::Mutex<Inner>,
}
impl SessionManager {
  fn resolve_account_effective_proxy(_: &Store, _: &Account) -> Result<Option<Url>, String> {
    Ok(None)
  }
  async fn app_data_dir(&self) -> PathBuf {
    self.inner.lock().await.app_data_dir.clone()
  }
  async fn read_protocol_cookie_header_for_key(
    &self,
    _: &AppHandle,
    key: &AccountKey,
  ) -> Result<String, String> {
    Ok(key.uuid.clone())
  }
  async fn read_protocol_cookie_header_no_spawn(
    &self,
    _: &AppHandle,
    key: &AccountKey,
  ) -> Result<String, String> {
    Ok(key.uuid.clone())
  }
}
#[derive(Default)]
pub struct Wire {
  history: HashMap<(String, String), Value>,
  sent: Vec<(String, String, String)>,
  opens: usize,
  reply_uncertain: bool,
  cards_fail: bool,
  cards: Value,
  approved: Vec<(String, String)>,
}
thread_local! {static W:std::cell::RefCell<Wire>=std::cell::RefCell::new(Wire::default());}
pub mod protocol_muse {
  pub mod chat_automation {
    use super::super::*;
    use chat_rule_events::{Card, Event, Session, Snapshot};
    pub struct Client(String);
    impl Client {
      pub async fn open(_: Option<&Url>, cookie: &str) -> Result<Self, String> {
        W.with(|w| w.borrow_mut().opens += 1);
        Ok(Self(cookie.into()))
      }
      pub async fn sessions(&mut self) -> Result<Vec<Session>, String> {
        Ok(
          ["main", "side", "unavailable"]
            .iter()
            .map(|s| Session {
              id: (*s).into(),
              title: (*s).into(),
              primary: *s == "main",
            })
            .collect(),
        )
      }
      pub async fn history(&mut self, sid: &str) -> Result<(i64, Vec<Event>), String> {
        let v = W
          .with(|w| {
            w.borrow()
              .history
              .get(&(self.0.clone(), sid.into()))
              .cloned()
          })
          .ok_or("fixture offline")?;
        chat_rule_events::history(&v, sid)
      }
      pub async fn cards(&mut self) -> Result<Snapshot, String> {
        if W.with(|w| w.borrow().cards_fail) {
          Err("fixture error".into())
        } else {
          W.with(|w| {
            let val = w.borrow().cards.clone();
            chat_rule_events::cards(&if val.is_null() { json!([]) } else { val })
          })
        }
      }
      pub async fn approve(&mut self, c: &Card) -> Result<(), String> {
        W.with(|w| w.borrow_mut().approved.push((self.0.clone(), c.id.clone())));
        Ok(())
      }
      pub async fn reply(&mut self, sid: &str, _: &str, text: &str) -> Result<(), String> {
        W.with(|w| {
          w.borrow_mut()
            .sent
            .push((self.0.clone(), sid.into(), text.into()))
        });
        if W.with(|w| w.borrow().reply_uncertain) {
          return Err("simulated lost acknowledgement".into());
        }
        Ok(())
      }
    }
  }
}
mod worker {
  use chat_rules::{Action, KeywordReply};
  include!("../../../src-tauri/src/session_manager/chat_automation.rs");
  #[tokio::test]
  async fn poll_exact_account_two_chats_ignore_echo_survive_partial_failure() {
    let dir = std::env::temp_dir().join(format!("muse-worker-test-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    struct Tmp(PathBuf);
    impl Drop for Tmp {
      fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
      }
    }
    let _tmp = Tmp(dir.clone());
    let m = SessionManager {
      approval_dispatch: std::sync::Mutex::new(chat_rules::ApprovalDispatch::default()),
      inner: tokio::sync::Mutex::new(Inner {
        app_data_dir: dir,
        chat_rule_config: Config::default(),
        chat_rule_status: HashMap::new(),
        chat_rule_diagnostics: HashMap::new(),
        chat_rules_error: None,
        store: Store {
          settings: Settings {
            auto_approve: false,
          },
          accounts: vec![Account {
            uuid: "a".into(),
            provider_id: ProviderId,
            auth_state: AuthState::Authenticated,
          }],
        },
      }),
    };
    let mut rule = Rule {
      manual_rearm: false,
      id: "r".into(),
      account: "a".into(),
      sessions: vec![
        "unavailable".into(),
        "main".into(),
        "side".into(),
        "deleted_sid".into(),
      ],
      enabled: true,
      action: Action::Reply {
        contains: "A".into(),
        text: " B ".into(),
      },
    };
    let reply = rule.clone();
    rule.id = "site".into();
    rule.action = Action::Site {
      host: "shop.example".into(),
    };
    let c = m.rule_save(vec![reply, rule], 0).await.unwrap().config;
    let set = |a: &str, s: &str, v| {
      W.with(|w| {
        w.borrow_mut().history.insert((a.into(), s.into()), v);
      })
    };
    let msg = |n, role: &str, text: &str| json!({"seq":n,"message_id":format!("m{n}"),"status":"done","role":role,"text":text});
    let mut cursor = HashMap::new();
    let mut transport = RuleTransport::default();
    let base = json!([msg(1, "assistant", "A history")]);
    for s in ["main", "side", "unselected", "deleted_sid"] {
      set("a", s, base.clone())
    }
    set("b", "main", base.clone());
    set("a", "unavailable", base);
    m.rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    assert!(W.with(|w| w.borrow().sent.is_empty()));
    for s in ["main", "side", "unselected", "deleted_sid"] {
      set(
        "a",
        s,
        json!([
          msg(1, "assistant", "A history"),
          msg(2, "assistant", "A two")
        ]),
      )
    }
    set("b", "main", json!([msg(2, "assistant", "A two")]));
    m.rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    assert_eq!(
      W.with(|w| w.borrow().opens),
      1,
      "healthy polls reuse one negotiated transport"
    );
    assert_eq!(
      W.with(|w| w.borrow().sent.clone()),
      vec![
        ("a".into(), "main".into(), " B ".into()),
        ("a".into(), "side".into(), " B ".into())
      ]
    );
    // Trigger a partial history outage; one session won't block the other
    // session's status or clear its durable fence.
    W.with(|w| {
      w.borrow_mut()
        .history
        .remove(&("a".into(), "unavailable".into()))
    });
    set(
      "a",
      "main",
      json!([
        msg(2, "assistant", "A two"),
        msg(3, "user", " B "),
        msg(4, "assistant", "A echo")
      ]),
    );
    let status = m
      .rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    assert!(status.contains("「main」回复冷却"));
    assert_eq!(W.with(|w| w.borrow().sent.len()), 2);
    set(
      "a",
      "main",
      json!([
        msg(4, "assistant", "A echo"),
        msg(5, "user", "new human turn"),
        msg(6, "assistant", "A again")
      ]),
    );
    m.rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    assert_eq!(W.with(|w| w.borrow().sent.len()), 3);
    assert_eq!(
      W.with(|w| w.borrow().opens),
      2,
      "failed read caused a fresh transport"
    );
    // Do not respond to older matching text if a subsequent assistant message supersedes it.
    set(
      "a",
      "main",
      json!([
        msg(6, "assistant", "A again"),
        msg(7, "user", "one more"),
        msg(8, "assistant", "A should be ignored"),
        msg(9, "assistant", "never mind")
      ]),
    );
    m.rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    assert_eq!(W.with(|w| w.borrow().sent.len()), 3);
    // A scheduled push with the SAME text on a later day is independent. No
    // human message is injected. Lose its ACK, restart, don't repeat, and still
    // serve the next day's distinct event exactly once.
    let dir = m.app_data_dir().await;
    let age = || {
      chat_rules::db(&dir)
        .unwrap()
        .execute("UPDATE reply_windows SET reserved_at=reserved_at-86401", [])
        .unwrap()
    };
    age();
    let periodic = msg(10, "assistant", "A 【请点一下】");
    set(
      "a",
      "main",
      json!([msg(9, "assistant", "never mind"), periodic]),
    );
    W.with(|w| w.borrow_mut().reply_uncertain = true);
    let st = m
      .rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    assert!(st.contains("未确认"));
    assert_eq!(W.with(|w| w.borrow().sent.len()), 4);
    W.with(|w| w.borrow_mut().reply_uncertain = false);
    age();
    cursor.clear();
    transport = RuleTransport::default();
    m.rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap(); // restart baseline
    let mut replay = periodic.clone();
    replay["seq"] = json!(11);
    set("a", "main", json!([periodic, replay]));
    m.rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    assert_eq!(W.with(|w| w.borrow().sent.len()), 4);
    set(
      "a",
      "main",
      json!([replay, msg(12, "assistant", "A 【请点一下】")]),
    );
    m.rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    m.rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    assert_eq!(W.with(|w| w.borrow().sent.len()), 5);
    // Saving a new config invalidates the old worker's ability to dispatch even in-flight.
    m.rule_save(vec![], c.version).await.unwrap();
    set(
      "a",
      "side",
      json!([msg(3, "user", "new"), msg(4, "assistant", "A")]),
    );
    m.rule_poll(&AppHandle, &c, "a", &mut cursor, &mut transport)
      .await
      .unwrap();
    assert_eq!(W.with(|w| w.borrow().sent.len()), 5);
  }
  #[tokio::test]
  async fn failing_unrelated_chat_and_planned_rotation_do_not_starve_site_rules() {
    let dir = std::env::temp_dir().join(format!("muse-site-test-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let m = SessionManager {
      approval_dispatch: std::sync::Mutex::new(chat_rules::ApprovalDispatch::default()),
      inner: tokio::sync::Mutex::new(Inner {
        app_data_dir: dir.clone(),
        chat_rule_config: Config::default(),
        chat_rule_status: HashMap::new(),
        chat_rule_diagnostics: HashMap::new(),
        chat_rules_error: None,
        store: Store {
          settings: Settings {
            auto_approve: false,
          },
          accounts: vec![Account {
            uuid: "a".into(),
            provider_id: ProviderId,
            auth_state: AuthState::Authenticated,
          }],
        },
      }),
    };
    let mut r = Rule {
      manual_rearm: false,
      id: "site".into(),
      enabled: true,
      account: "a".into(),
      sessions: vec!["side".into()],
      action: Action::Site {
        host: "shop.example".into(),
      },
    };
    let site = r.clone();
    r.id = "reply".into();
    r.sessions = vec!["unavailable".into()];
    r.action = Action::Reply {
      contains: "A".into(),
      text: "B".into(),
    };
    let c = m.rule_save(vec![site, r], 0).await.unwrap().config;
    let mut cur = HashMap::new();
    let mut transport = RuleTransport::default();
    m.rule_poll(&AppHandle, &c, "a", &mut cur, &mut transport)
      .await
      .unwrap();
    let card = |id: &str| json!({"approval_id":id,"approval_type":"egress","session_id":"side","status":"pending","host":"shop.example","method":"GET","url":"https://shop.example/test","message_revision":3,"decision_options":["allow_once"]});
    W.with(|w| w.borrow_mut().cards = json!([card("first")]));
    m.rule_poll(&AppHandle, &c, "a", &mut cur, &mut transport)
      .await
      .unwrap();
    assert_eq!(
      W.with(|w| w.borrow().approved.clone()),
      vec![("a".into(), "first".into())]
    );
    // Simulate the unavailable chat becoming reachable so an otherwise healthy
    // connection can reach its planned expiry. A new approval in that interval is new.
    W.with(|w| {
      w.borrow_mut()
        .history
        .insert(("a".into(), "unavailable".into()), json!([]))
    });
    m.rule_poll(&AppHandle, &c, "a", &mut cur, &mut transport)
      .await
      .unwrap();
    transport.opened = Some(Instant::now() - Duration::from_secs(181));
    W.with(|w| w.borrow_mut().cards = json!([card("first"), card("second")]));
    m.rule_poll(&AppHandle, &c, "a", &mut cur, &mut transport)
      .await
      .unwrap();
    assert_eq!(
      W.with(|w| w.borrow().approved.clone()),
      vec![("a".into(), "first".into()), ("a".into(), "second".into())]
    );
    std::fs::remove_dir_all(dir).unwrap();
  }
  #[tokio::test]
  async fn transport_reconnects_on_route_credentials_or_expiry() {
    let mut t = RuleTransport::default();
    let mut cursors = HashMap::new();
    t.connect(None, "a", &mut cursors).await.unwrap();
    t.connect(None, "a", &mut cursors).await.unwrap();
    assert_eq!(W.with(|w| w.borrow().opens), 1);
    cursors.insert("main".into(), Cursor::default());
    let proxy = Url::parse("http://127.0.0.1:1080").unwrap();
    t.connect(Some(&proxy), "a", &mut cursors).await.unwrap();
    assert!(cursors.is_empty());
    t.connect(Some(&proxy), "a renewed", &mut cursors)
      .await
      .unwrap();
    assert_eq!(W.with(|w| w.borrow().opens), 3);
    t.opened = Some(Instant::now() - Duration::from_secs(181));
    t.connect(Some(&proxy), "a renewed", &mut cursors)
      .await
      .unwrap();
    assert_eq!(W.with(|w| w.borrow().opens), 4);
  }
  #[tokio::test]
  async fn global_and_scoped_reply_approval_coexist_and_claim_once() {
    let dir = std::env::temp_dir().join(format!("muse-coexist-test-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let m = SessionManager {
      approval_dispatch: std::sync::Mutex::new(chat_rules::ApprovalDispatch::default()),
      inner: tokio::sync::Mutex::new(Inner {
        app_data_dir: dir.clone(),
        chat_rule_config: Config::default(),
        chat_rule_status: HashMap::new(),
        chat_rule_diagnostics: HashMap::new(),
        chat_rules_error: None,
        store: Store {
          settings: Settings { auto_approve: true },
          accounts: vec![Account {
            uuid: "a".into(),
            provider_id: ProviderId,
            auth_state: AuthState::Authenticated,
          }],
        },
      }),
    };
    let rule = Rule {
      manual_rearm: false,
      id: "r".into(),
      account: "a".into(),
      sessions: vec!["main".into(), "side".into()],
      enabled: true,
      action: Action::Conversation {
        reply: Some(KeywordReply {
          contains: "A".into(),
          text: "B".into(),
        }),
        approve: true,
      },
    };
    let view = m.rule_save(vec![rule], 0).await.unwrap();
    assert!(view.global_approve);
    let c = view.config;
    let msg = |seq, role: &str, text: &str| json!({"seq":seq,"message_id":format!("m{seq}"),"status":"done","role":role,"text":text});
    W.with(|w| {
      for sid in ["main", "side"] {
        w.borrow_mut().history.insert(
          ("a".into(), sid.into()),
          json!([msg(1, "assistant", "old")]),
        );
      }
    });
    let mut cur = HashMap::new();
    let mut transport = RuleTransport::default();
    m.rule_poll(&AppHandle, &c, "a", &mut cur, &mut transport)
      .await
      .unwrap();
    assert!(m
      .approval_dispatch
      .lock()
      .unwrap()
      .global("a", "already-global"));
    let card = |id: &str, sid: &str, tool: &str| json!({"approval_id":id,"session_id":sid,"approval_type":"tool_consent","tool_name":tool,"status":"pending","decision_options":["allow_once"]});
    W.with(|w| {
      let mut w = w.borrow_mut();
      w.history.insert(
        ("a".into(), "main".into()),
        json!([msg(1, "assistant", "old"), msg(2, "assistant", "A")]),
      );
      w.cards = json!([
        card("already-global", "main", "read_file"),
        card("new", "side", "list_files"),
        card("foreign", "unavailable", "read_file"),
        card("payment", "main", "payment_checkout")
      ]);
    });
    m.rule_poll(&AppHandle, &c, "a", &mut cur, &mut transport)
      .await
      .unwrap();
    assert_eq!(
      W.with(|w| w.borrow().sent.clone()),
      vec![("a".into(), "main".into(), "B".into())]
    );
    assert_eq!(
      W.with(|w| w.borrow().approved.clone()),
      vec![("a".into(), "new".into())]
    );
    assert!(!m.approval_dispatch.lock().unwrap().global("a", "new"));
    {
      m.inner.lock().await.store.settings.auto_approve = false;
    }
    m.rule_poll(&AppHandle, &c, "a", &mut cur, &mut transport)
      .await
      .unwrap();
    assert_eq!(W.with(|w| w.borrow().approved.len()), 1);
    std::fs::remove_dir_all(dir).unwrap();
  }
}
