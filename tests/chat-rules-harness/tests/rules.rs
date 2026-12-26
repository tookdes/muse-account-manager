use muse_chat_rules_tests::{chat_rule_events::*, chat_rules::*};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
fn rule() -> Rule {
  Rule {
    manual_rearm: false,
    id: "r1".into(),
    account: "a".into(),
    sessions: vec!["main".into(), "side1".into()],
    enabled: true,
    action: Action::Reply {
      contains: "A".into(),
      text: "B".into(),
    },
  }
}
fn row(seq: i64, id: &str, role: &str, text: &str) -> Value {
  json!({"seq":seq,"payload":{"message_id":id,"role":role,"status":"done","display_text":text}})
}
fn cap() -> Value {
  json!({"approval_id":"p","session_id":"side1","status":"pending","approval_type":"egress","host":"store.example","method":"GET","url":"https://store.example/item","decision_options":[{"kind":"allow_once"}],"message_revision":3})
}
fn card_snapshot(rows: Vec<Value>) -> Snapshot {
  cards(&json!({"result":{"pending_approvals":rows}})).unwrap()
}
struct Temp(PathBuf);
impl Drop for Temp {
  fn drop(&mut self) {
    let _ = fs::remove_dir_all(&self.0);
  }
}
fn temp() -> Temp {
  let p = std::env::temp_dir().join(format!(
    "muse-test-{}-{:?}",
    std::process::id(),
    std::thread::current().id()
  ));
  fs::create_dir_all(&p).unwrap();
  Temp(p)
}
#[test]
fn selected_only() {
  let c = Config {
    version: 1,
    rules: vec![rule()],
  };
  assert!(c.selected("a", "main").next().is_some());
  assert!(c.selected("a", "side1").next().is_some());
  for (a, s) in [("b", "main"), ("a", "side2"), ("a", ""), ("", "main")] {
    assert!(c.selected(a, s).next().is_none())
  }
  assert!(!Config::default().enabled());
}
#[test]
fn no_wildcard_or_whitespace_or_duplicate_rule() {
  let mut r = rule();
  assert!(validate(&[r.clone()]).is_ok());
  assert!(validate(&[r.clone(), r.clone()]).is_err());
  r.sessions = vec!["*".into()];
  assert!(validate(&[r.clone()]).is_err());
  let mut r = rule();
  for bad in [
    "*.example.com",
    "https://site.example",
    "ok.example/path",
    "site.example:8443",
  ] {
    r.action = Action::Site { host: bad.into() };
    assert!(validate(&[r.clone()]).is_err())
  }
}
#[test]
fn sessions_use_explicit_primary_not_first_or_title() {
  let v = json!({"ok":true,"result":{"sessions":[{"id":"a","title":"主聊天"},{"id":"b","title":"H","is_primary":true},{"id":"c","is_archived":true},{"id":"b"}]}});
  let s = sessions(&v).unwrap();
  assert_eq!(s.len(), 2);
  assert_eq!((&s[0].id[..], s[0].primary), ("b", true));
  assert!(!s[1].primary)
}
#[test]
fn baseline_dedup_rewind_and_recold() {
  let mut c = Cursor::default();
  let v = |seq| history(&json!([row(seq, "msg", "assistant", " A ")]), "main").unwrap();
  let (m, e) = v(5);
  assert!(c.advance(m, e).is_empty());
  let (m, e) = v(5);
  assert!(c.advance(m, e).is_empty());
  let (m, e) = v(3);
  assert!(c.advance(m, e).is_empty());
  let (m, e) = v(5);
  assert!(c.advance(m, e).is_empty());
  let (m, e) = v(6);
  assert_eq!(c.advance(m, e)[0].text, " A ");
  let (m, e) = v(7);
  assert!(Cursor::default().advance(m, e).is_empty())
}
#[test]
fn rejects_foreign_self_fake_tool_and_nonfinal() {
  let mut foreign = row(5, "x", "assistant", "A");
  foreign["session_id"] = json!("other");
  let mut pending = row(7, "z", "assistant", "A");
  pending["status"] = json!("streaming");
  let v = json!([foreign,pending,{"seq":10,"event":"message.tool","role":"assistant","id":"tool","text":"A"},row(2,"y","user","B"),row(3,"a","assistant","A"),{"seq":9,"role":"assistant","text":"A"}]);
  let (m, rs) = history(&v, "main").unwrap();
  assert_eq!(m, 10);
  assert_eq!(rs.iter().filter(|e| e.complete).count(), 2);
  assert!(rs[0].user);
  assert!(!rs[1].user);
  assert!(history(&json!({"session_id":"other","chat_events":[]}), "main").is_err());
}
#[test]
fn account_chat_scoped_ledger_survives_reopen_and_cas() {
  let t = temp();
  let c = Config {
    version: 1,
    rules: vec![rule()],
  };
  save(&t.0, &c, 0).unwrap();
  assert!(save(&t.0, &c, 0).is_err());
  assert_eq!(load(&t.0).unwrap().version, 1);
  let act = |a, s, ev, txt| {
    claim(
      &mut db(&t.0).unwrap(),
      &c,
      a,
      s,
      "reply",
      ev,
      Some(("node", txt, true)),
    )
    .unwrap()
  };
  assert!(act("a", "main", "m", "B"));
  assert!(!act("a", "main", "m", "B"));
  assert!(act("a", "side1", "m", "B"));
  assert!(act("b", "main", "m", "B"));
  human(
    &db(&t.0).unwrap(),
    "a",
    "main",
    &["node"],
    "different representation",
  )
  .unwrap();
  assert!(!act("a", "main", "m2", "X"));
  human(&db(&t.0).unwrap(), "a", "main", &["server-assigned"], "B").unwrap();
  assert!(!act("a", "main", "m2", "X"));
  human(&db(&t.0).unwrap(), "a", "main", &["genuine-human"], "go on").unwrap();
  assert!(!act("a", "main", "m", "B"));
  assert!(
    !act("a", "main", "m2", "X"),
    "old suppressed event never replays"
  );
  assert!(act("a", "main", "m3", "X"));
  let c2 = Config {
    version: 2,
    rules: vec![],
  };
  save(&t.0, &c2, 1).unwrap();
  assert!(!claim(&mut db(&t.0).unwrap(), &c, "a", "main", "site", "new", None).unwrap());
}
#[test]
fn baseline_card_never_replays_after_disappearance() {
  let mut c = Cursor::default();
  let snap = card_snapshot(vec![cap()]);
  assert!(c.new_cards(&snap, "side1").is_empty());
  assert!(c.new_cards(&card_snapshot(vec![]), "side1").is_empty());
  assert!(c.new_cards(&snap, "side1").is_empty());
}
#[test]
fn baseline_unrecognised_card_does_not_become_eligible_later() {
  let mut c = Cursor::default();
  let mut old = cap();
  old.as_object_mut().unwrap().remove("session_id");
  assert!(c.new_cards(&card_snapshot(vec![old]), "side1").is_empty());
  assert!(c.new_cards(&card_snapshot(vec![cap()]), "side1").is_empty())
}
#[test]
fn new_exact_card_one_time_only_in_owner() {
  let mut c = Cursor::default();
  let mut other = Cursor::default();
  let empty = card_snapshot(vec![]);
  assert!(c.new_cards(&empty, "side1").is_empty());
  assert!(other.new_cards(&empty, "main").is_empty());
  let snap = card_snapshot(vec![cap()]);
  assert!(other.new_cards(&snap, "main").is_empty());
  let q = c.new_cards(&snap, "side1");
  assert_eq!(q.len(), 1);
  assert_eq!(q[0].legacy_site_host.as_deref(), Some("store.example"));
  assert_eq!(q[0].revision, Some(3));
  assert!(c.new_cards(&snap, "side1").is_empty())
}
#[test]
fn ambiguous_purchase_credentials_and_ownerless_stay_manual() {
  let mut changes = vec![];
  for (k, v) in [
    ("approval_type", json!("buy")),
    ("amount", json!(2)),
    ("method", json!("POST")),
    ("context", json!({"domain":"other.example"})),
    ("order", json!({})),
    ("status", json!("done")),
    ("decision_options", json!(["allow_always"])),
    ("url", json!("https://other.example")),
    ("tool_name", json!("checkout")),
    ("credential_selection_required", json!(true)),
    ("metadata", json!({"session_id":"main"})),
  ] {
    let mut a = cap();
    a[k] = v;
    changes.push(a)
  }
  for key in [
    "host",
    "message_revision",
    "decision_options",
    "session_id",
    "approval_type",
  ] {
    let mut v = cap();
    v.as_object_mut().unwrap().remove(key);
    v["root_session_id"] = json!("side1");
    changes.push(v)
  }
  for v in changes {
    assert!(card_snapshot(vec![v.clone()]).eligible.is_empty(), "{v}");
  }
  assert!(card_snapshot(vec![cap(), cap()]).eligible.is_empty())
}

#[test]
fn methods_urls_and_ownership_must_be_affirmative() {
  for (k, v) in [
    ("root_session_id", json!("other")),
    ("method", json!(null)),
    ("method", json!(true)),
    ("url", json!(null)),
    ("url", json!("http://store.example")),
    ("url", json!("https://store.example:8443")),
    ("request", json!({"method":"POST"})),
    (
      "destination",
      json!({"host":"store.example","method":"PATCH"}),
    ),
  ] {
    let mut q = cap();
    q[k] = v;
    assert!(card_snapshot(vec![q.clone()]).eligible.is_empty(), "{q}");
  }
  for k in ["method", "url"] {
    let mut q = cap();
    q.as_object_mut().unwrap().remove(k);
    assert!(card_snapshot(vec![q]).eligible.is_empty())
  }
}
#[test]
fn incomplete_later_finalized_and_canonical_id() {
  let mut c = Cursor::default();
  let (h, r) = history(&json!([]), "s").unwrap();
  c.advance(h, r);
  let mut partial = row(2, "real-server-id", "assistant", "A");
  partial["payload"]["status"] = json!("streaming");
  let (h, r) = history(&json!([partial.clone()]), "s").unwrap();
  let e = c.advance(h, r);
  assert!(!e[0].complete);
  partial["payload"]["status"] = json!("done");
  partial["id"] = json!("wrapper-id");
  let (h, r) = history(&json!([partial.clone()]), "s").unwrap();
  let e = c.advance(h, r);
  assert!(e[0].complete);
  assert_eq!(e[0].ids, vec!["real-server-id"]);
  let (h, r) = history(&json!([partial.clone()]), "s").unwrap();
  assert!(c.advance(h, r).is_empty());
  partial["payload"].as_object_mut().unwrap().remove("status");
  let (_, r) = history(&json!([partial.clone()]), "s").unwrap();
  assert!(!r[0].complete);
  partial["payload"]["status"] = json!("done");
  partial["payload"]
    .as_object_mut()
    .unwrap()
    .remove("message_id");
  let (_, r) = history(&json!([partial]), "s").unwrap();
  assert!(!r[0].complete);
}

#[test]
fn nested_owners_revision_and_id_must_agree() {
  let h =
    json!({"result":{"session_id":"foreign","data":{"chat_events":[row(1,"m","assistant","A")]}}});
  assert!(history(&h, "s").is_err());
  for (k, v) in [
    ("expected_message_revision", json!(9)),
    ("approval_id", json!("other")),
    ("metadata", json!({"session_id":"other"})),
  ] {
    let mut w = json!({"approval":cap()});
    w[k] = v;
    assert!(card_snapshot(vec![w.clone()]).eligible.is_empty(), "{w}");
  }
}

#[test]
fn null_aliases_are_absent_not_authority_or_conflict() {
  let mut h = row(1, "actual-id", "assistant", "A");
  h["session_id"] = Value::Null;
  h["message_id"] = Value::Null;
  h["status"] = Value::Null;
  h["payload"]["session_id"] = json!("s");
  h["payload"]["display_text"] = Value::Null;
  h["payload"]["content"] = json!("A content");
  let (_, rs) = history(&json!({"chat_events":null,"messages":[h.clone()]}), "s").unwrap();
  assert!(rs[0].complete);
  assert_eq!(rs[0].ids, vec!["actual-id"]);
  assert_eq!(rs[0].text, "A content");
  h["status"] = json!(true);
  assert!(!history(&json!([h.clone()]), "s").unwrap().1[0].complete);
  h["status"] = Value::Null;
  h["session_id"] = json!(true);
  assert!(history(&json!([h]), "s").is_err());

  let mut c = cap();
  c["approval_id"] = Value::Null;
  c["approvalId"] = json!("p");
  c["sessionId"] = Value::Null;
  c["parent_session_id"] = Value::Null;
  c["destination_domain"] = Value::Null;
  c["http_method"] = Value::Null;
  c["message_revision"] = Value::Null;
  c["expected_message_revision"] = json!(3);
  c["decision_options"] = Value::Null;
  c["allowed_decisions"] = json!(["allow_once"]);
  c["metadata"] = json!({"session_id":null,"type":"domain"});
  c["destination"] = json!({"type":"domain","hostname":"store.example"});
  c["request"] = json!({"type":"http","method":"GET","url":"https://store.example/item"});
  let wrapper = json!({"approval":c.clone(),"type":"approval","status":null,"approval_id":null});
  assert_eq!(card_snapshot(vec![wrapper.clone()]).eligible.len(), 1);
  for (key, val) in [
    ("method", json!(true)),
    ("session_id", json!(true)),
    ("approval_type", json!(true)),
    ("allowed_decisions", json!(true)),
    ("url", json!("https://other.example")),
    ("expected_message_revision", json!(true)),
  ] {
    let mut wrong = c.clone();
    wrong[key] = val;
    assert!(card_snapshot(vec![wrong]).eligible.is_empty(), "{key}");
  }
  for (k, v) in [
    ("request", json!("POST")),
    ("approval", json!(42)),
    ("metadata", json!(true)),
    ("server_presentation", json!("bad")),
  ] {
    let mut q = cap();
    q[k] = v;
    assert!(card_snapshot(vec![q]).eligible.is_empty(), "{k}");
  }
  let mut contradictory = wrapper.clone();
  contradictory["allowed_decisions"] = json!(["deny"]);
  assert!(card_snapshot(vec![contradictory]).eligible.is_empty());
  let mut bad_opt = cap();
  bad_opt["decision_options"] = json!([{"kind": "allow_once","decision":"deny"}]);
  assert!(card_snapshot(vec![bad_opt]).eligible.is_empty());
  let mut no_type = c.clone();
  no_type["approval_type"] = Value::Null;
  assert!(
    card_snapshot(vec![json!({"approval":no_type,"type":"egress"})])
      .eligible
      .is_empty(),
    "wrapper alone doesn't authorize"
  );
  let mut bad = wrapper;
  bad["approval"]["metadata"]["type"] = json!("checkout");
  assert!(card_snapshot(vec![bad]).eligible.is_empty());
}

#[test]
fn recovery_requires_prior_anchor_and_preserves_seen_cards() {
  let baseline = row(10, "anchor", "assistant", "old");
  let next = row(11, "new", "assistant", "A");
  let mut c = Cursor::default();
  let (h, r) = history(&json!([baseline.clone()]), "s").unwrap();
  c.advance(h, r);
  c.history_failed();
  let (h, r) = history(&json!([baseline.clone(), next.clone()]), "s").unwrap();
  assert_eq!(c.advance(h, r)[0].text, "A");
  c.history_failed();
  let (h, r) = history(&json!([row(100, "long-gap", "assistant", "A")]), "s").unwrap();
  assert!(
    c.advance(h, r).is_empty(),
    "history window no longer contains the old anchor"
  );
  let (h, r) = history(&json!([row(101, "after-gap", "assistant", "A")]), "s").unwrap();
  assert_eq!(c.advance(h, r).len(), 1);
  c.history_failed();
  let (h, r) = history(
    &json!([
      row(101, "different-id", "assistant", "old"),
      row(102, "wrong-new", "assistant", "A")
    ]),
    "s",
  )
  .unwrap();
  assert!(
    c.advance(h, r).is_empty(),
    "same sequence but wrong identity is not continuity"
  );
  c.history_failed();
  let (h, r) = history(
    &json!([
      row(102, "wrong-new", "assistant", "A"),
      row(104, "missing-seq", "assistant", "A")
    ]),
    "s",
  )
  .unwrap();
  assert!(
    c.advance(h, r).is_empty(),
    "old anchor alone is insufficient when history has an unexplained sequence gap"
  );
  let old = card_snapshot(vec![cap()]);
  c.new_cards(&old, "side1");
  c.cards_failed();
  assert!(c.new_cards(&card_snapshot(vec![]), "side1").is_empty());
  assert!(
    c.new_cards(&old, "side1").is_empty(),
    "temporarily absent old card remains seen"
  );
}

#[test]
fn ordinary_non_site_native_read_actions_need_explicit_owner_and_one_time_choice() {
  let base = json!({"approval_id":"r","session_id":"side1","status":"pending","approval_type":"tool_consent","tool_name":"read_file","decision_options":[{"kind":"allow_always"},{"kind":"allow_once"},{"kind":"deny","destructive":true}]});
  let c = card_snapshot(vec![base.clone()]);
  let card = c.eligible.get("r").unwrap();
  assert_eq!(card.sid, "side1");
  assert_eq!(card.decision, "allow_once");
  assert_eq!(card.legacy_site_host, None);
  assert_eq!(card.revision, None);
  let mut allow = base.clone();
  allow["decision_options"] = json!(["allow"]);
  assert_eq!(card_snapshot(vec![allow]).eligible["r"].decision, "allow");
  for (key, value) in [
    ("session_id", json!(null)),
    ("decision_options", json!(["allow_always"])),
    ("status", json!("resolved")),
    ("tool_name", json!("shell")),
    ("tool_name", json!("upload_file")),
    ("tool_name", json!("delete_file")),
    ("approval_type", json!("payment_checkout")),
    ("credential_selection_required", json!(true)),
    ("amount", json!(42)),
    ("title", json!("确认购买商品")),
    ("metadata", json!({"session_id":"foreign"})),
    ("input_mode", json!("password")),
    ("method", json!("POST")),
    ("command", json!("rm -rf /")),
  ] {
    let mut v = base.clone();
    v[key] = value;
    let s = card_snapshot(vec![v]);
    assert!(s.eligible.is_empty(), "{key}");
    assert_eq!(s.manual_count, 1);
  }
}
#[test]
fn shared_dispatch_and_old_site_rule_migration_are_narrow() {
  let mut r = rule();
  r.action = Action::Site {
    host: "store.example".into(),
  };
  let t = temp();
  let c = Config {
    version: 1,
    rules: vec![r.clone()],
  };
  save(&t.0, &c, 0).unwrap();
  let loaded = load(&t.0).unwrap();
  assert_eq!(loaded.rules[0].action, r.action);
  assert!(r.action.approves(Some("store.example")));
  assert!(!r.action.approves(Some("other.example")));
  assert!(!r.action.approves(None));
  let mut d = ApprovalDispatch::load(&t.0, &loaded);
  assert!(d.global("a", "old-global"));
  assert!(!d.scoped("a", "old-global"));
  assert!(!d.global("a", "old-global"));
  assert!(d.scoped("a", "scoped"));
  assert!(!d.global("a", "scoped"));
  assert!(d.global("other", "scoped"));
  assert!(claim(
    &mut db(&t.0).unwrap(),
    &loaded,
    "a",
    "main",
    "site",
    "old-site",
    None
  )
  .unwrap());
  assert!(!claim(
    &mut db(&t.0).unwrap(),
    &loaded,
    "a",
    "side1",
    "approval",
    "old-site",
    None
  )
  .unwrap());
  let mut restarted = ApprovalDispatch::load(&t.0, &loaded);
  assert!(!restarted.global("a", "old-site"));
}

#[test]
fn zero_cost_transaction_remains_manual_and_diagnostic_never_exposes_raw_data() {
  let raw = json!({"approval_id":"private-card-id","session_id":"private-session","status":"pending","approval_type":"order_confirmation",
 "order":{"merchant":"PrivateMerchantName","total":0,"currency":"CNY","fees":0,"recipient":"PrivateAddress","password":"secret-pass"},
 "description":"secret item name","decision_options":["allow_once"],"metadata":{"token":"secret-token"}});
  let s = card_snapshot(vec![raw]);
  assert!(s.eligible.is_empty());
  let shape = s.manual_shapes.join("\n");
  assert!(
    shape.contains("order.total=number:zero")
      && shape.contains("order.currency=currency:CNY")
      && shape.contains("order.fees=number:zero")
  );
  for secret in [
    "private-card-id",
    "private-session",
    "PrivateMerchantName",
    "PrivateAddress",
    "secret-pass",
    "secret item name",
    "secret-token",
  ] {
    assert!(!shape.contains(secret), "{secret}")
  }
}

#[test]
fn every_distinct_reply_is_immediate_and_manual_opt_in_is_durable() {
  let t = temp();
  let c = Config {
    version: 1,
    rules: vec![rule()],
  };
  save(&t.0, &c, 0).unwrap();
  let mut d = db(&t.0).unwrap();
  let claim_reply = |d: &mut rusqlite::Connection, event: &str, strict| {
    claim(
      d,
      &c,
      "a",
      "main",
      "reply",
      event,
      Some(("node", "点", strict)),
    )
    .unwrap()
  };
  // No clock manipulation or human interruption: all distinct IDs are new.
  for i in 0..12 {
    let id = format!("periodic-{i}");
    assert!(claim_reply(&mut d, &id, false));
    assert!(
      !claim_reply(&mut d, &id, false),
      "same ID is never repeated"
    );
  }
  assert!(!claim_reply(&mut d, "manual", true));
  drop(d);
  let mut d = db(&t.0).unwrap();
  assert!(!claim_reply(&mut d, "periodic-0", false));
  assert!(
    !claim_reply(&mut d, "manual", false),
    "do not queue suppressed matches"
  );
  assert!(claim_reply(&mut d, "new-event", false));
  human(&d, "a", "main", &["human"], "continue").unwrap();
  assert!(claim_reply(&mut d, "new-manual", true));
}

#[test]
fn legacy_time_windows_and_fences_do_not_limit_default_rules() {
  let t = temp();
  let r:Rule=serde_json::from_value(json!({"id":"r","enabled":true,"account":"a","sessions":["main"],"action":{"kind":"reply","contains":"请点一下","text":"点"}})).unwrap();
  assert!(!r.manual_rearm, "deployed configs require no re-save");
  let c = Config {
    version: 1,
    rules: vec![r],
  };
  save(&t.0, &c, 0).unwrap();
  let mut d = db(&t.0).unwrap();
  // Model a previous release's active cooldown and pre-send reservation.
  d.execute_batch("CREATE TABLE reply_windows(account TEXT NOT NULL,sid TEXT NOT NULL,event TEXT NOT NULL,reserved_at INTEGER NOT NULL,PRIMARY KEY(account,sid,event));
    INSERT INTO reply_windows VALUES('a','main','old-msg',unixepoch());
    CREATE TABLE reply_window_migrated(v INTEGER);
    INSERT INTO fences VALUES('a','main','old','fp');
    INSERT INTO claims VALUES('a','main','reply','old-msg');").unwrap();
  assert!(!claim(
    &mut d,
    &c,
    "a",
    "main",
    "reply",
    "old-msg",
    Some(("node", "点", false))
  )
  .unwrap());
  assert!(claim(
    &mut d,
    &c,
    "a",
    "main",
    "reply",
    "fresh",
    Some(("node", "点", false))
  )
  .unwrap());
  assert!(claim(
    &mut d,
    &c,
    "a",
    "main",
    "reply",
    "fresh-2",
    Some(("node", "点", false))
  )
  .unwrap());
  assert!(!claim(
    &mut d,
    &c,
    "a",
    "main",
    "reply",
    "strict",
    Some(("node", "点", true))
  )
  .unwrap());
  assert_eq!(load(&t.0).unwrap().version, 1);
}
