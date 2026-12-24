//! Authentication for the user's configured sync server. No advertising or promotion requests.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

static SHARED_HTTP_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();

fn is_allowed_server_base(raw: &str) -> Option<String> {
  let clean = raw.trim().trim_end_matches('/');
  if clean.is_empty() || crate::self_hosted_sync::is_retired_official_server_url(clean) {
    return None;
  }
  let parsed = Url::parse(clean).ok()?;
  if parsed.query().is_some() || parsed.fragment().is_some() {
    return None;
  }
  let allowed = parsed.scheme() == "https"
    || (parsed.scheme() == "http"
      && parsed.host_str().is_some_and(|h| {
        h.eq_ignore_ascii_case("127.0.0.1") || h.eq_ignore_ascii_case("localhost")
      }));
  if allowed {
    Some(clean.to_string())
  } else {
    None
  }
}

fn shared_http_client() -> Result<&'static reqwest::Client, String> {
  let res = SHARED_HTTP_CLIENT.get_or_init(|| {
    crate::platform::new_reqwest_client_builder()
      .user_agent(format!(
        "multi-agent-account-manager/{}",
        env!("CARGO_PKG_VERSION")
      ))
      .build()
      .map_err(|e| format!("初始化网络客户端失败: {e}"))
  });
  res.as_ref().map_err(Clone::clone)
}

fn extract_api_error(status: reqwest::StatusCode, body: &str) -> String {
  if let Ok(val) = serde_json::from_str::<Value>(body) {
    if let Some(msg) = val
      .get("message")
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      return msg.to_string();
    }
  }
  format!("请求失败 ({})", status.as_u16())
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TurnstilePublicConfig {
  pub enabled: bool,
  pub site_key: String,
  pub require_email_code: bool,
  pub require_register: bool,
  pub server_origin: String,
  pub widget_base_url: String,
}

pub async fn fetch_server_turnstile_config(base_url: &str) -> Result<TurnstilePublicConfig, String> {
  let clean_base = is_allowed_server_base(base_url)
    .ok_or_else(|| "服务端地址无效".to_string())?;
  let parsed = Url::parse(&clean_base).map_err(|_| "服务端地址无效".to_string())?;
  let server_origin = parsed.origin().ascii_serialization();
  let widget_base_url = format!("{clean_base}/v1/auth/turnstile");
  let client = shared_http_client()?;
  let url = format!("{clean_base}/health");
  let resp = client
    .get(&url)
    .timeout(Duration::from_secs(8))
    .send()
    .await
    .map_err(|e| format!("读取服务端验证配置失败: {e}"))?;
  if !resp.status().is_success() {
    return Ok(TurnstilePublicConfig {
      server_origin,
      widget_base_url,
      ..Default::default()
    });
  }
  let val: Value = resp.json().await.unwrap_or(Value::Null);
  let ts = val.get("turnstile");
  let enabled = ts
    .and_then(|v| v.get("enabled"))
    .and_then(|v| v.as_bool())
    .unwrap_or(false);
  let site_key = ts
    .and_then(|v| v.get("siteKey"))
    .and_then(|v| v.as_str())
    .unwrap_or("")
    .trim()
    .to_string();
  let active = enabled && !site_key.is_empty();
  let require_email_code = active
    && ts
      .and_then(|v| v.get("requireEmailCode"))
      .and_then(|v| v.as_bool())
      .unwrap_or(false);
  let require_register = active
    && ts
      .and_then(|v| v.get("requireRegister"))
      .and_then(|v| v.as_bool())
      .unwrap_or(false);
  Ok(TurnstilePublicConfig {
    enabled: active,
    site_key,
    require_email_code,
    require_register,
    server_origin,
    widget_base_url,
  })
}

pub async fn send_account_email_code(
  base_url: &str,
  token: &str,
  email: &str,
  turnstile_token: Option<&str>,
) -> Result<String, String> {
  let clean_base = is_allowed_server_base(base_url)
    .ok_or_else(|| "服务端地址无效".to_string())?;
  let clean_email = email.trim();
  if clean_email.is_empty() {
    return Err("请输入邮箱地址".to_string());
  }
  let client = shared_http_client()?;
  let url = format!("{clean_base}/v1/auth/email/send-code");
  let mut payload = json!({ "email": clean_email });
  if let Some(ts) = turnstile_token.map(str::trim).filter(|s| !s.is_empty()) {
    payload["turnstileToken"] = Value::String(ts.to_string());
  }
  let resp = client
    .post(&url)
    .timeout(Duration::from_secs(15))
    .bearer_auth(token.trim())
    .json(&payload)
    .send()
    .await
    .map_err(|e| format!("发送验证码失败: {e}"))?;
  let status = resp.status();
  let text = resp.text().await.unwrap_or_default();
  if !status.is_success() {
    return Err(extract_api_error(status, &text));
  }
  let msg = serde_json::from_str::<Value>(&text)
    .ok()
    .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(ToString::to_string))
    .unwrap_or_else(|| "验证码已发送到你的邮箱".to_string());
  Ok(msg)
}

pub async fn bind_account_email(
  base_url: &str,
  token: &str,
  email: &str,
  code: &str,
) -> Result<String, String> {
  let clean_base = is_allowed_server_base(base_url)
    .ok_or_else(|| "服务端地址无效".to_string())?;
  let clean_email = email.trim();
  let clean_code = code.trim();
  if clean_email.is_empty() || clean_code.is_empty() {
    return Err("请填写邮箱和验证码".to_string());
  }
  let client = shared_http_client()?;
  let url = format!("{clean_base}/v1/auth/email/bind");
  let resp = client
    .post(&url)
    .timeout(Duration::from_secs(12))
    .bearer_auth(token.trim())
    .json(&json!({ "email": clean_email, "code": clean_code }))
    .send()
    .await
    .map_err(|e| format!("绑定邮箱失败: {e}"))?;
  let status = resp.status();
  let text = resp.text().await.unwrap_or_default();
  if !status.is_success() {
    return Err(extract_api_error(status, &text));
  }
  Ok("邮箱绑定成功".to_string())
}
