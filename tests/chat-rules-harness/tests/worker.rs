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
  legacy_approval_used_this_run: bool,
  app_data_dir: PathBuf,
  chat_rule_config: chat_rules::Config,
  chat_rule_status: HashMap<String, String>,
  chat_rules_error: Option<String>,
  store: Store,
}
struct SessionManager {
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
}
thread_local! {static W:std::cell::RefCell<Wire>=std::cell::RefCell::new(Wire::default());}
pub mod protocol_muse {
  pub mod chat_automation {
    use super::super::*;
    use chat_rule_events::{Card, Event, Session, Snapshot};
    pub struct Client(String);
    impl Client {
      pub async fn open(_: Option<&Url>, cookie: &str) -> Result<Self, String> {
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
        Err("fixture error".into())
      }
      pub async fn approve(&mut self, _: &Card) -> Result<(), String> {
        panic!("not approved")
      }
      pub async fn reply(&mut self, sid: &str, _: &str, text: &str) -> Result<(), String> {
        W.with(|w| {
          w.borrow_mut()
            .sent
            .push((self.0.clone(), sid.into(), text.into()))
        });
        Ok(())
      }
    }
  }
}
mod worker {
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
      inner: tokio::sync::Mutex::new(Inner {
        legacy_approval_used_this_run: false,
        app_data_dir: dir,
        chat_rule_config: Config::default(),
        chat_rule_status: HashMap::new(),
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
    let base = json!([msg(1, "assistant", "A history")]);
    for s in ["main", "side", "unselected", "deleted_sid"] {
      set("a", s, base.clone())
    }
    set("b", "main", base);
    m.rule_poll(&AppHandle, &c, "a", &mut cursor).await.unwrap();
    assert!(W.with(|w| w.borrow().sent.is_empty()));
    for s in ["main", "side", "unselected", "deleted_sid"] {
      set("a", s, json!([msg(2, "assistant", "A two")]))
    }
    set("b", "main", json!([msg(2, "assistant", "A two")]));
    m.rule_poll(&AppHandle, &c, "a", &mut cursor).await.unwrap();
    assert_eq!(
      W.with(|w| w.borrow().sent.clone()),
      vec![
        ("a".into(), "main".into(), " B ".into()),
        ("a".into(), "side".into(), " B ".into())
      ]
    );
    set(
      "a",
      "main",
      json!([msg(3, "user", " B "), msg(4, "assistant", "A echo")]),
    );
    m.rule_poll(&AppHandle, &c, "a", &mut cursor).await.unwrap();
    assert_eq!(W.with(|w| w.borrow().sent.len()), 2);
    set(
      "a",
      "main",
      json!([
        msg(5, "user", "new human turn"),
        msg(6, "assistant", "A again")
      ]),
    );
    m.rule_poll(&AppHandle, &c, "a", &mut cursor).await.unwrap();
    assert_eq!(W.with(|w| w.borrow().sent.len()), 3);
    // Do not respond to older matching text if a subsequent assistant message supersedes it.
    set(
      "a",
      "main",
      json!([
        msg(7, "user", "one more"),
        msg(8, "assistant", "A should be ignored"),
        msg(9, "assistant", "never mind")
      ]),
    );
    m.rule_poll(&AppHandle, &c, "a", &mut cursor).await.unwrap();
    assert_eq!(W.with(|w| w.borrow().sent.len()), 3);
    // Saving a new config invalidates the old worker's ability to dispatch even in-flight.
    m.rule_save(vec![], c.version).await.unwrap();
    set(
      "a",
      "side",
      json!([msg(3, "user", "new"), msg(4, "assistant", "A")]),
    );
    m.rule_poll(&AppHandle, &c, "a", &mut cursor).await.unwrap();
    assert_eq!(W.with(|w| w.borrow().sent.len()), 3);
  }
  #[tokio::test]
  async fn existing_global_blocks_scoped_arming() {
    let m = SessionManager {
      inner: tokio::sync::Mutex::new(Inner {
        legacy_approval_used_this_run: false,
        app_data_dir: PathBuf::new(),
        chat_rule_config: Config::default(),
        chat_rule_status: HashMap::new(),
        chat_rules_error: None,
        store: Store {
          settings: Settings { auto_approve: true },
          accounts: vec![],
        },
      }),
    };
    let r = Rule {
      id: "r".into(),
      account: "a".into(),
      sessions: vec!["s".into()],
      enabled: true,
      action: Action::Site {
        host: "shop.example".into(),
      },
    };
    assert!(m
      .rule_save(vec![r], 0)
      .await
      .err()
      .unwrap()
      .contains("全局"));
    {
      let mut l = m.inner.lock().await;
      l.store.settings.auto_approve = false;
      l.legacy_approval_used_this_run = true;
    }
    let r = Rule {
      id: "r".into(),
      account: "a".into(),
      sessions: vec!["s".into()],
      enabled: true,
      action: Action::Site {
        host: "shop.example".into(),
      },
    };
    assert!(m
      .rule_save(vec![r], 0)
      .await
      .err()
      .unwrap()
      .contains("完全退出"));
  }
}
