use super::*;
use crate::{
  chat_rule_events::{Cursor, Session},
  chat_rules::{self, Config, Rule},
  protocol_muse::chat_automation::Client,
};
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};
#[derive(Serialize)]
pub struct View {
  pub config: Config,
  pub status: HashMap<String, String>,
  pub global_approve: bool,
  pub diagnostics: HashMap<String, Vec<String>>,
}

// One transport per account worker; cookies and proxy identity are hashed for
// comparison only. No credentials are added to the settings or rule database.
#[derive(Default)]
struct RuleTransport {
  client: Option<Client>,
  binding: Option<String>,
  opened: Option<Instant>,
}
impl RuleTransport {
  fn drop_client(&mut self) {
    self.client = None;
    self.opened = None;
  }
  fn disconnected(&mut self, cur: &mut HashMap<String, Cursor>) {
    self.drop_client();
    for cursor in cur.values_mut() {
      cursor.disconnected();
    }
  }
  async fn connect(
    &mut self,
    proxy: Option<&Url>,
    cookie: &str,
    cur: &mut HashMap<String, Cursor>,
  ) -> Result<&mut Client, String> {
    let binding = chat_rules::fingerprint(&format!(
      "{}:{}|{}",
      cookie.len(),
      cookie,
      proxy.map(Url::as_str).unwrap_or("")
    ));
    if self.binding.as_ref() != Some(&binding) {
      // A changed account credential or route may point at a different backend.
      // Never continue an old cursor through that identity change.
      cur.clear();
      self.disconnected(cur);
      self.binding = Some(binding);
    }
    if self
      .opened
      .is_some_and(|t| t.elapsed() >= Duration::from_secs(180))
    {
      // Planned socket rotation is not a failed history/card read. The next
      // snapshot remains a normal poll unless the open itself fails or stalls.
      self.drop_client();
    }
    if self.client.is_none() {
      self.client = Some(Client::open(proxy, cookie).await?);
      self.opened = Some(Instant::now());
    }
    self
      .client
      .as_mut()
      .ok_or_else(|| "Muse 协议尚未连接".into())
  }
}
impl SessionManager {
  async fn rule_key(&self, account: &str) -> Result<(AccountKey, Option<Url>), String> {
    let l = self.inner.lock().await;
    let a = l
      .store
      .accounts
      .iter()
      .find(|a| {
        a.uuid == account && a.provider_id.is_muse() && a.auth_state == AuthState::Authenticated
      })
      .ok_or("该 Muse 账号未登录或已移除")?;
    let proxy = Self::resolve_account_effective_proxy(&l.store, a)?;
    Ok((
      AccountKey {
        provider_id: ProviderId::muse(),
        uuid: account.to_string(),
      },
      proxy,
    ))
  }
  pub async fn rule_view(&self) -> Result<View, String> {
    let l = self.inner.lock().await;
    if let Some(e) = &l.chat_rules_error {
      return Err(e.clone());
    }
    Ok(View {
      config: l.chat_rule_config.clone(),
      status: l.chat_rule_status.clone(),
      global_approve: l.store.settings.auto_approve,
      diagnostics: l.chat_rule_diagnostics.clone(),
    })
  }
  pub async fn rule_save(&self, rules: Vec<Rule>, version: u64) -> Result<View, String> {
    chat_rules::validate(&rules)?;
    let mut l = self.inner.lock().await;
    if let Some(e) = &l.chat_rules_error {
      return Err(e.clone());
    }
    if version != l.chat_rule_config.version {
      return Err("规则已更新，请重新打开".into());
    }
    for r in rules.iter().filter(|r| r.enabled) {
      if !l
        .store
        .accounts
        .iter()
        .any(|a| a.provider_id.is_muse() && a.uuid == r.account)
      {
        return Err("规则所选账号已移除".into());
      }
    }
    let c = Config {
      version: version.checked_add(1).ok_or("配置版本溢出")?,
      rules,
    };
    chat_rules::save(&l.app_data_dir, &c, version)?;
    l.chat_rule_config = c.clone();
    if let Ok(mut dispatch) = self.approval_dispatch.lock() {
      dispatch.configure(&c);
    }
    l.chat_rule_status.clear();
    l.chat_rule_diagnostics.clear();
    Ok(View {
      config: c,
      status: HashMap::new(),
      global_approve: l.store.settings.auto_approve,
      diagnostics: HashMap::new(),
    })
  }
  pub async fn rule_sessions(
    &self,
    app: &AppHandle,
    account: &str,
  ) -> Result<Vec<Session>, String> {
    let (key, proxy) = self.rule_key(account).await?;
    let cookie = self
      .read_protocol_cookie_header_for_key(app, &key)
      .await
      .map_err(|_| "无法读取账号登录状态")?;
    Client::open(proxy.as_ref(), &cookie)
      .await?
      .sessions()
      .await
  }
  async fn rule_claim(
    &self,
    config: &Config,
    account: &str,
    sid: &str,
    kind: &str,
    id: &str,
    reply: Option<(&str, &str, bool)>,
  ) -> Result<bool, String> {
    // Serialize config changes, account deletion and the durable claim. Only dispatched requests cannot be recalled.
    let l = self.inner.lock().await;
    if config.version != l.chat_rule_config.version
      || !l.store.accounts.iter().any(|a| {
        a.provider_id.is_muse() && a.uuid == account && a.auth_state == AuthState::Authenticated
      })
    {
      return Ok(false);
    }
    if kind == "approval"
      && !self
        .approval_dispatch
        .lock()
        .map_err(|_| "审批协调不可用")?
        .scoped(account, id)
    {
      return Ok(false);
    }
    chat_rules::claim(
      &mut chat_rules::db(&l.app_data_dir)?,
      config,
      account,
      sid,
      kind,
      id,
      reply,
    )
  }
  async fn rule_poll(
    &self,
    app: &AppHandle,
    c: &Config,
    account: &str,
    cur: &mut HashMap<String, Cursor>,
    transport: &mut RuleTransport,
  ) -> Result<String, String> {
    let (key, proxy) = self.rule_key(account).await?;
    let cookie = self
      .read_protocol_cookie_header_no_spawn(app, &key)
      .await
      .map_err(|_| "登录状态不可用，请先打开一次账号")?;
    let connect_started = Instant::now();
    let client = transport.connect(proxy.as_ref(), &cookie, cur).await?;
    if connect_started.elapsed() > Duration::from_secs(90) {
      for cursor in cur.values_mut() {
        cursor.rebaseline();
      }
    }
    // Re-check concrete IDs on this authenticated account. Some servers fall back
    // to their main room for an unknown/deleted SID; never dispatch into that fallback.
    let listed: std::collections::BTreeMap<String, String> = match client.sessions().await {
      Ok(rows) => rows.into_iter().map(|s| (s.id, s.title)).collect(),
      Err(e) => {
        transport.disconnected(cur);
        return Err(e);
      }
    };
    let mut count = 0u32;
    let mut missed = 0u32;
    let mut waiting = Vec::new();
    let mut transport_failed = false;
    let ids: BTreeSet<&String> = c
      .rules
      .iter()
      .filter(|r| r.enabled && r.account == account)
      .flat_map(|r| &r.sessions)
      .collect();
    let approvals = if c
      .rules
      .iter()
      .any(|r| r.enabled && r.account == account && r.action.has_approval())
    {
      match client.cards().await {
        Ok(v) => Some(v),
        Err(_) => {
          missed += 1;
          transport_failed = true;
          for cur in cur.values_mut() {
            cur.cards_failed();
          }
          None
        }
      }
    } else {
      None
    };
    for sid in ids {
      if !listed.contains_key(sid) {
        cur.remove(sid);
        missed += 1;
        continue;
      }
      let cursor = cur.entry(sid.clone()).or_default();
      if c.selected(account, sid).any(|r| r.action.reply().is_some()) {
        if let Ok((max, rows)) = client.history(sid).await {
          let events = cursor.advance(max, rows);
          // Only a genuinely new human message may re-arm a conversation after its own response.
          // If multiple turns arrived in one poll, do not send a now-stale reply to the previous turn.
          let mut proposed = None;
          if !events.is_empty() {
            let dir = self.app_data_dir().await;
            let db = chat_rules::db(&dir)?;
            for e in events {
              proposed = None;
              if !e.complete {
                continue;
              }
              if e.user {
                chat_rules::human(
                  &db,
                  account,
                  sid,
                  &e.ids.iter().map(String::as_str).collect::<Vec<_>>(),
                  &e.text,
                )?;
              } else if let Some(text) = c.selected(account, sid).find_map(|r| {
                r.action
                  .reply()
                  .filter(|(contains, _)| e.text.contains(contains))
                  .map(|(_, text)| (text.to_string(), r.manual_rearm))
              }) {
                proposed = Some((e.ids[0].clone(), text));
              }
            }
          }
          if let Some((event, (text, manual))) = proposed {
            let node = Uuid::new_v4().to_string();
            if self
              .rule_claim(
                c,
                account,
                sid,
                "reply",
                &event,
                Some((&node, &text, manual)),
              )
              .await?
            {
              if client.reply(sid, &node, &text).await.is_ok() {
                count += 1
              } else {
                transport_failed = true;
                missed += 1;
              }
            }
          }
        } else {
          cursor.history_failed();
          transport_failed = true;
          missed += 1;
        }
        let dir = self.app_data_dir().await;
        let db = chat_rules::db(&dir)?;
        if chat_rules::fenced(&db, account, sid)? {
          let label = &listed[sid];
          let seconds = chat_rules::wait_seconds(&db, account, sid)?;
          if c
            .selected(account, sid)
            .any(|r| r.action.reply().is_some() && !r.manual_rearm)
            && seconds > 0
          {
            waiting.push(format!(
              "「{label}」回复冷却 {} 分钟",
              seconds.saturating_add(59) / 60
            ));
          }
          if c
            .selected(account, sid)
            .any(|r| r.action.reply().is_some() && r.manual_rearm)
          {
            waiting.push(format!("「{label}」手动模式等待新的人工消息"));
          }
        }
      }
      if let Some(all) = &approvals {
        for card in cursor.new_cards(all, sid) {
          let matches = c
            .selected(account, sid)
            .any(|r| r.action.approves(card.legacy_site_host.as_deref()));
          if matches
            && self
              .rule_claim(c, account, sid, "approval", &card.id, None)
              .await?
          {
            if client.approve(&card).await.is_ok() {
              count += 1
            } else {
              transport_failed = true;
              missed += 1;
            }
          }
        }
      }
    }
    if transport_failed {
      // Successful per-channel snapshots are still valid even if a different
      // selected chat failed. Reopen next poll without erasing their baselines.
      transport.drop_client();
    }
    let mut status = if missed > 0 {
      format!("本轮已提交 {count} 项，{missed} 项读取或提交未确认；请手动查看")
    } else if count == 0 {
      "监听中".to_string()
    } else {
      format!("本轮已提交 {count} 项")
    };
    if let Some(all) = &approvals {
      {
        let mut l = self.inner.lock().await;
        if c.version == l.chat_rule_config.version {
          l.chat_rule_diagnostics
            .insert(account.to_string(), all.manual_shapes.clone());
        }
      }
      status.push_str(&format!(
        "；原生卡片 {} 张，需人工/未识别 {} 张",
        all.pending_count, all.manual_count
      ));
    }
    if !waiting.is_empty() {
      status.push_str("；");
      status.push_str(&waiting.join("、"));
    }
    Ok(status)
  }
  pub(super) fn start_chat_rules(self: &Arc<Self>, app: AppHandle) {
    let mgr = Arc::clone(self);
    tauri::async_runtime::spawn(async move {
      let mut jobs: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
      loop {
        let cfg = mgr.inner.lock().await.chat_rule_config.clone();
        let accounts: BTreeSet<_> = cfg
          .rules
          .iter()
          .filter(|r| r.enabled)
          .map(|r| r.account.clone())
          .collect();
        jobs.retain(|_, j| !j.is_finished());
        for account in accounts {
          if jobs.contains_key(&account) {
            continue;
          }
          let m = Arc::clone(&mgr);
          let a = app.clone();
          let id = account.clone();
          jobs.insert(
            account,
            tokio::spawn(async move {
              let mut version = None;
              let mut cursors = HashMap::new();
              let mut transport = RuleTransport::default();
              let mut last = Instant::now();
              loop {
                let config = m.inner.lock().await.chat_rule_config.clone();
                if !config.rules.iter().any(|r| r.enabled && r.account == id) {
                  break;
                }
                if version != Some(config.version) {
                  cursors.clear();
                  transport = RuleTransport::default();
                  version = Some(config.version)
                } else if last.elapsed() > Duration::from_secs(90) {
                  transport.disconnected(&mut cursors);
                  for cursor in cursors.values_mut() {
                    cursor.rebaseline();
                  }
                }
                let res = m
                  .rule_poll(&a, &config, &id, &mut cursors, &mut transport)
                  .await;
                let failed = res.is_err();
                let status = res.unwrap_or_else(|e| e);
                last = Instant::now();
                {
                  let mut l = m.inner.lock().await;
                  if config.version == l.chat_rule_config.version {
                    l.chat_rule_status.insert(id.clone(), status);
                  }
                }
                if failed {
                  transport.disconnected(&mut cursors);
                }
                tokio::time::sleep(Duration::from_secs(if failed { 30 } else { 8 })).await;
              }
            }),
          );
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
      }
    });
  }
}
