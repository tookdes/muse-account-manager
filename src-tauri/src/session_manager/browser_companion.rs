use super::*;

impl SessionManager {
  #[cfg(desktop)]
  pub(crate) async fn list_bridge_accounts(&self) -> Vec<crate::browser_bridge::BridgeAccountItem> {
    let locked = self.inner.lock().await;
    let mut items = Vec::new();
    for acc in &locked.store.accounts {
      if acc.auth_state != AuthState::Authenticated {
        continue;
      }
      if !(acc.provider_id.is_muse()
        || acc.provider_id.is_hark()
        || acc.provider_id.is_cue()
        || acc.provider_id.is_dot()
        || acc.provider_id.is_xiaodou())
      {
        continue;
      }
      let provider_name = resolve_provider(&acc.provider_id)
        .map(|s| s.info.short_name)
        .unwrap_or_else(|| acc.provider_id.as_str().to_string());
      items.push(crate::browser_bridge::BridgeAccountItem {
        provider_id: acc.provider_id.as_str().to_string(),
        provider_name,
        uuid: acc.uuid.clone(),
        alias: acc.alias.clone(),
        is_external: false,
        supports_vision: acc.provider_id.is_muse() || acc.provider_id.is_hark(),
      });
    }
    for ext in &locked.store.external_agents {
      let ak = ext.account_key();
      items.push(crate::browser_bridge::BridgeAccountItem {
        provider_id: ak.provider_id.as_str().to_string(),
        provider_name: "API / CLI".to_string(),
        uuid: ak.uuid,
        alias: ext.name.clone(),
        is_external: true,
        supports_vision: false,
      });
    }
    items
  }

  #[cfg(desktop)]
  #[allow(clippy::too_many_arguments)]
  pub(crate) async fn execute_bridge_ai_turn(
    self: &Arc<Self>,
    app: &AppHandle,
    provider_id: &ProviderId,
    raw_uuid: &str,
    prompt: &str,
    attachments: &[crate::protocol_client::DirectUploadAttachment],
    progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    cancel_rx: tokio::sync::oneshot::Receiver<()>,
  ) -> Result<String, String> {
    self
      .execute_bridge_ai_turn_with_options(
        app,
        provider_id,
        raw_uuid,
        prompt,
        attachments,
        None,
        progress_tx,
        cancel_rx,
      )
      .await
  }

  #[cfg(desktop)]
  #[allow(clippy::too_many_arguments)]
  pub(crate) async fn execute_bridge_ai_turn_with_options(
    self: &Arc<Self>,
    app: &AppHandle,
    provider_id: &ProviderId,
    raw_uuid: &str,
    prompt: &str,
    attachments: &[crate::protocol_client::DirectUploadAttachment],
    muse_side_chat_title: Option<&str>,
    progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    mut cancel_rx: tokio::sync::oneshot::Receiver<()>,
  ) -> Result<String, String> {
    let uuid = if provider_id.is_external() {
      let trimmed = raw_uuid.trim();
      if trimmed.is_empty() {
        return Err("无效的外部成员 ID".to_string());
      }
      trimmed.to_string()
    } else {
      normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?
    };
    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid: uuid.clone(),
    };

    let (proxy_url, timezone, external_agent, active_cue_agent, dot_profile_dir) = {
      let locked = self.inner.lock().await;
      if provider_id.is_external() {
        let ext = locked
          .store
          .external_agents
          .iter()
          .find(|e| e.account_key() == key)
          .ok_or_else(|| "未找到对应的 API / CLI 成员配置".to_string())?
          .clone();
        (None, None, Some(ext), None, locked.app_data_dir.clone())
      } else {
        let spec =
          resolve_provider(provider_id).ok_or_else(|| "未找到对应的服务配置".to_string())?;
        let acc = locked
          .store
          .accounts
          .iter()
          .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
          .ok_or_else(|| format!("未找到对应的 {} 账号", spec.info.short_name))?
          .clone();
        if acc.auth_state != AuthState::Authenticated {
          return Err(format!("请先完成该 {} 账号的登录授权", spec.info.short_name));
        }
        let proxy_url = Self::resolve_account_effective_proxy(&locked.store, &acc)?;
        let timezone = acc.timezone.clone().or_else(|| {
          acc.proxy_pool_id.as_deref().and_then(|pid| {
            locked
              .store
              .proxy_pools
              .iter()
              .find(|p| p.id == pid)
              .and_then(|p| p.timezone.clone())
          })
        });
        let cue_prof = if key.provider_id.is_cue() {
          acc
            .active_cue_agent_uid
            .as_deref()
            .and_then(|aid| acc.cue_agents.iter().find(|p| p.agent_uid == aid))
            .or_else(|| acc.cue_agents.first())
            .cloned()
        } else {
          None
        };
        let dot_dir = locked.app_data_dir.join("profiles").join(&key.uuid);
        (proxy_url, timezone, None, cue_prof, dot_dir)
      }
    };

    if let Some(ext) = external_agent {
      let res = tokio::select! {
        _ = &mut cancel_rx => Err("__CANCELLED__".to_string()),
        r = async {
          match ext.kind {
            ExternalAgentKind::OpenaiApi => {
              crate::group_transport::execute_openai_api_turn(
                &ext,
                "你是帮助用户分析当前网页并规划下一步操作的助手，请直接清晰回复。",
                prompt,
                |partial| {
                  if let Some(ref tx) = progress_tx {
                    let _ = tx.send(partial);
                  }
                },
              )
              .await
            }
            ExternalAgentKind::LocalCli => {
              crate::group_transport::execute_local_cli_turn(&ext, prompt, |partial| {
                if let Some(ref tx) = progress_tx {
                  let _ = tx.send(partial);
                }
              })
              .await
            }
          }
        } => r,
      };
      return res;
    }

    let cookie_header = self
      .read_protocol_cookie_header_for_key(app, &key)
      .await
      .unwrap_or_default();
    let has_dot_auth = key.provider_id.is_dot()
      && (crate::protocol_dot::has_oauth_credentials(&dot_profile_dir)
        || crate::protocol_dot::has_dot_auth_cookie(&cookie_header));
    let missing_auth = if key.provider_id.is_dot() {
      !has_dot_auth
    } else {
      cookie_header.trim().is_empty()
        || (key.provider_id.is_cue() && crate::protocol_cue::extract_cue_token(&cookie_header).is_none())
        || (key.provider_id.is_xiaodou()
          && crate::protocol_xiaodou::extract_xiaodou_session(&cookie_header).is_none())
        || (key.provider_id.is_gemini()
          && !crate::protocol_gemini::has_gemini_auth_cookie(&cookie_header))
    };
    if missing_auth {
      return Err("该账号登录态缺失或已过期，请先在叠号中重新登录".to_string());
    }

    let outcome = tokio::select! {
      _ = &mut cancel_rx => return Err("__CANCELLED__".to_string()),
      out = async {
        let _channel_guard = self.acquire_account_protocol_channel(&key).await;
        let initial = if key.provider_id.is_hark() {
          crate::protocol_hark::send_and_poll_reply(
            proxy_url.as_ref(),
            &cookie_header,
            timezone.as_deref(),
            prompt,
            attachments,
            None,
            progress_tx.clone(),
            None,
          )
          .await
        } else if key.provider_id.is_muse() {
          if let Some(side_title) = muse_side_chat_title.map(str::trim).filter(|s| !s.is_empty()) {
            self
              .send_muse_side_chat_with_tracking(
                &key,
                side_title,
                proxy_url.as_ref(),
                &cookie_header,
                prompt,
                attachments,
                progress_tx.clone(),
                None,
              )
              .await
          } else {
            self
              .send_muse_protocol_with_tracking(
                &key,
                proxy_url.as_ref(),
                &cookie_header,
                prompt,
                attachments,
                progress_tx.clone(),
                None,
              )
              .await
          }
        } else if key.provider_id.is_xiaodou() {
          crate::protocol_xiaodou::send_and_stream_reply(
            proxy_url.as_ref(),
            &cookie_header,
            prompt,
            true,
            progress_tx.clone(),
            None,
          )
          .await
        } else if key.provider_id.is_gemini() {
          crate::protocol_gemini::send_and_stream_reply(
            &dot_profile_dir,
            &key.uuid,
            proxy_url.as_ref(),
            &cookie_header,
            prompt,
            attachments,
            None,
            progress_tx.clone(),
          )
          .await
        } else if key.provider_id.is_dot() {
          crate::protocol_dot::send_and_stream_reply_with_profile(
            &dot_profile_dir,
            proxy_url.as_ref(),
            &cookie_header,
            prompt,
            None,
            progress_tx.clone(),
          )
          .await
        } else {
          let _cue_guard = self.acquire_cue_ws_turn(&key.uuid).await;
          let cue_prompt = active_cue_agent
            .as_ref()
            .and_then(|prof| Self::format_cue_role_prompt(prof, prompt))
            .unwrap_or_else(|| prompt.to_string());
          crate::protocol_cue::send_and_stream_reply(
            proxy_url.as_ref(),
            &cookie_header,
            timezone.as_deref(),
            &cue_prompt,
            None,
            progress_tx.clone(),
          )
          .await
        };
        auto_resolve_protocol_approvals(
          &key.provider_id,
          proxy_url.as_ref(),
          &cookie_header,
          None,
          &self.auto_approve,
          &self.approval_dispatch,
          &key.uuid,
          true,
          initial,
          progress_tx,
        )
        .await
      } => out,
    };

    match outcome {
      crate::protocol_client::ProtocolOutcome::Ok(reply) => Ok(reply.text),
      crate::protocol_client::ProtocolOutcome::NeedsAuth(msg) => {
        self.invalidate_windows_protocol_cookie_cache(&base_account_key(&key));
        Err(msg)
      }
      crate::protocol_client::ProtocolOutcome::FallbackWebView(msg) => Err(msg),
      crate::protocol_client::ProtocolOutcome::NeedsApproval { approval, .. } => {
        Err(format!("服务端需要高危操作确认：{}", approval.summary))
      }
    }
  }

  #[cfg(desktop)]
  pub async fn get_browser_bridge_status(&self) -> crate::storage::BrowserBridgeStatus {
    self.browser_bridge.status()
  }

  #[cfg(desktop)]
  pub async fn update_browser_bridge_config(
    self: &Arc<Self>,
    app: &AppHandle,
    enabled: bool,
    port: u16,
    max_agent_steps: u8,
    require_approval_for_sensitive: bool,
    regenerate_token: bool,
  ) -> Result<(ManagerSnapshot, crate::storage::BrowserBridgeStatus), String> {
    if port < 1024 {
      return Err("端口号须在 1024 ~ 65535 之间".to_string());
    }
    let clamped_steps = max_agent_steps.clamp(1, 30);
    let (next_cfg, snap) = {
      let mut locked = self.inner.lock().await;
      let mut cfg = locked.store.settings.browser_bridge.clone();
      cfg.enabled = enabled;
      cfg.port = port;
      cfg.max_agent_steps = clamped_steps;
      cfg.require_approval_for_sensitive = require_approval_for_sensitive;
      if regenerate_token || (enabled && cfg.token.trim().is_empty()) {
        cfg.token = crate::browser_bridge::generate_bridge_token();
      }
      locked.store.settings.browser_bridge = cfg.clone();
      locked.persist_metadata()?;
      self.mark_store_dirty();
      let snap = Self::snapshot_from_locked(&locked);
      (cfg, snap)
    };

    self.emit_snapshot(app, &snap);
    self
      .browser_bridge
      .sync_with_config(Arc::clone(self), app.clone(), next_cfg)
      .await;
    let status = self.browser_bridge.status();
    Ok((snap, status))
  }

  #[cfg(desktop)]
  pub async fn open_browser_extension_dir(&self) -> Result<String, String> {
    let app_data_dir = {
      let locked = self.inner.lock().await;
      locked.app_data_dir.clone()
    };
    let dir = crate::browser_bridge::export_bundled_extension(&app_data_dir)?;
    #[cfg(target_os = "macos")]
    {
      if std::process::Command::new("open")
        .arg("-R")
        .arg(&dir)
        .spawn()
        .is_err()
      {
        open::that_detached(&dir).map_err(|e| format!("打开扩展目录失败: {e}"))?;
      }
    }
    #[cfg(target_os = "windows")]
    {
      if std::process::Command::new("explorer")
        .arg(format!("/select,{}", dir.display()))
        .spawn()
        .is_err()
      {
        open::that_detached(&dir).map_err(|e| format!("打开扩展目录失败: {e}"))?;
      }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
      open::that_detached(&dir).map_err(|e| format!("打开扩展目录失败: {e}"))?;
    }
    Ok(dir.to_string_lossy().to_string())
  }

  #[cfg(desktop)]
  pub(crate) async fn list_bridge_notes(&self) -> Vec<(String, String, Vec<String>, bool, u64)> {
    let locked = self.inner.lock().await;
    locked
      .store
      .notes
      .iter()
      .take(40)
      .map(|n| {
        (
          n.id.clone(),
          n.title.clone(),
          n.tags.clone(),
          n.pinned,
          n.updated_at_ms,
        )
      })
      .collect()
  }

  #[cfg(desktop)]
  #[allow(clippy::too_many_arguments)]
  pub(crate) async fn save_bridge_note(
    &self,
    app: &AppHandle,
    note_id: Option<&str>,
    title: &str,
    content: &str,
    tags: Vec<String>,
    append: bool,
    source_label: Option<&str>,
  ) -> Result<(String, String), String> {
    if append {
      let body: String = content.trim_end().chars().take(50_000).collect();
      if body.trim().is_empty() {
        return Err("追加内容不能为空".to_string());
      }
      let appended = {
        let mut locked = self.inner.lock().await;
        let target_id = note_agent::resolve_target_note(&locked.store.notes, note_id, Some(title))
          .map(|n| n.id.clone());
        if let Some(tid) = target_id {
          let mut saved_title = String::new();
          if let Some(existing) = locked.store.notes.iter_mut().find(|n| n.id == tid) {
            if existing.content.trim().is_empty() {
              existing.content = body.clone();
            } else {
              let merged = format!("{}\n\n{}", existing.content.trim_end(), body);
              existing.content = merged.chars().take(50_000).collect();
            }
            for raw_tag in &tags {
              let clean: String = raw_tag.trim().chars().take(24).collect();
              if !clean.is_empty()
                && existing.tags.len() < 10
                && !existing.tags.iter().any(|t| t.eq_ignore_ascii_case(&clean))
              {
                existing.tags.push(clean);
              }
            }
            existing.updated_at_ms = now_ms();
            saved_title = existing.title.clone();
          }
          Self::sort_notes_vec(&mut locked.store.notes);
          locked.persist_metadata()?;
          self.mark_store_dirty();
          Some((tid, saved_title, Self::snapshot_from_locked(&locked)))
        } else {
          None
        }
      };
      if let Some((tid, saved_title, snap)) = appended {
        self.emit_snapshot(app, &snap);
        return Ok((tid, saved_title));
      }
    }

    let snap = self
      .upsert_note(app, note_id, title, content, tags, false, source_label)
      .await?;
    let resolved = note_agent::resolve_target_note(&snap.notes, note_id, Some(title))
      .or_else(|| snap.notes.first())
      .map(|n| (n.id.clone(), n.title.clone()))
      .unwrap_or_else(|| (String::new(), title.trim().to_string()));
    Ok(resolved)
  }

  #[cfg(desktop)]
  pub(crate) async fn build_bridge_note_prompt_section(
    &self,
    provider_id: &ProviderId,
  ) -> Option<String> {
    if provider_id.is_hark() {
      return None;
    }
    let locked = self.inner.lock().await;
    if !locked.store.settings.ai_note_access_enabled {
      return None;
    }
    Some(note_agent::build_note_index_prompt(&locked.store.notes))
  }

  #[cfg(desktop)]
  pub(crate) async fn apply_bridge_note_actions(
    &self,
    app: &AppHandle,
    raw_reply: &str,
    orig_prompt: &str,
    source_label: &str,
    allow_read_followup: bool,
  ) -> (Vec<AiNoteActionRecord>, Option<String>) {
    let parsed = note_agent::parse_note_actions(raw_reply);
    if parsed.is_empty() {
      return (Vec::new(), None);
    }
    let (records, followup_opt, snap_opt) = {
      let mut locked = self.inner.lock().await;
      if !locked.store.settings.ai_note_access_enabled {
        return (Vec::new(), None);
      }
      let (records, read_payloads, store_mutated) = Self::apply_parsed_note_actions_locked(
        &mut locked.store,
        parsed,
        source_label,
        allow_read_followup,
      );
      if store_mutated {
        locked.persist_or_notify(MessageWrites::Unchanged);
        self.mark_store_dirty();
      }
      let followup = if read_payloads.is_empty() {
        None
      } else {
        Some(note_agent::build_read_followup_prompt(
          orig_prompt,
          &read_payloads,
        ))
      };
      let snap = if store_mutated {
        Some(Self::snapshot_from_locked(&locked))
      } else {
        None
      };
      (records, followup, snap)
    };
    if let Some(snap) = snap_opt {
      self.emit_snapshot(app, &snap);
    }
    (records, followup_opt)
  }

  #[cfg(desktop)]
  pub(crate) async fn resolve_bridge_note_action(
    &self,
    app: &AppHandle,
    record: &mut AiNoteActionRecord,
    approve: bool,
  ) -> Result<(), String> {
    let snap_opt = {
      let mut locked = self.inner.lock().await;
      let mutated = Self::resolve_single_note_action_locked(&mut locked.store, record, approve)?;
      if mutated {
        locked.persist_metadata()?;
        self.mark_store_dirty();
        Some(Self::snapshot_from_locked(&locked))
      } else {
        None
      }
    };
    if let Some(snap) = snap_opt {
      self.emit_snapshot(app, &snap);
    }
    Ok(())
  }

  #[cfg(desktop)]
  pub(crate) async fn undo_bridge_note_action(
    &self,
    app: &AppHandle,
    record: &mut AiNoteActionRecord,
  ) -> Result<(), String> {
    let snap = {
      let mut locked = self.inner.lock().await;
      Self::undo_single_note_action_locked(&mut locked.store, record)?;
      locked.persist_metadata()?;
      self.mark_store_dirty();
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(())
  }
}
