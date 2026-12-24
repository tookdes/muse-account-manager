// Local preference for every Windows WebView2 environment in this process.
// Do not sync it or mutate OS-wide settings.
use std::{fs, io, path::Path};

const MARKER: &str = "webview2-software-render.enabled";

pub fn preference(dir: &Path, enabled: Option<bool>) -> io::Result<bool> {
  let path = dir.join(MARKER);
  match enabled {
    Some(true) => { fs::create_dir_all(dir)?; fs::write(&path, b"1\n")?; }
    Some(false) => match fs::remove_file(&path) {
      Err(e) if e.kind() == io::ErrorKind::NotFound => (),
      result => result?,
    },
    None => (),
  }
  path.try_exists()
}

// WebViews that reuse a browser/profile environment must agree on the
// environment options. Save the preference to disk immediately, but freeze
// its effective value until the next complete application restart.
#[derive(Clone, Copy, Debug, Default)]
struct StartupRendering {
  software: bool,
}

impl StartupRendering {
  fn load(dir: &Path) -> io::Result<Self> {
    Ok(Self { software: preference(dir, None)? })
  }

  fn browser_args(self, existing: &str, recovery: bool) -> String {
    let mut args = existing.to_owned();
    if self.software || recovery {
      for switch in ["--disable-gpu", "--disable-gpu-compositing"] {
        if !existing.split_ascii_whitespace().any(|s| s == switch) {
          if !args.is_empty() { args.push(' '); }
          args.push_str(switch);
        }
      }
    }
    args
  }
}

#[cfg(windows)]
static STARTUP_RENDERING: std::sync::OnceLock<StartupRendering> = std::sync::OnceLock::new();

#[cfg(windows)]
pub fn prepare(dir: &Path) -> io::Result<()> {
  let mode = StartupRendering::load(dir)?;
  let _ = STARTUP_RENDERING.set(mode);
  Ok(())
}

// AdditionalBrowserArguments is supplied via Tauri's builder rather than
// WEBVIEW2_* environment overrides, which high-integrity (elevated) hosts
// intentionally ignore. The caller supplies its full existing arguments,
// including its profile's proxy server, autoplay and cache configuration.
#[cfg(windows)]
pub fn browser_args(existing: &str, recovery: bool) -> String {
  STARTUP_RENDERING.get().copied().unwrap_or_default().browser_args(existing, recovery)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn software_render_switches_keep_other_flags_and_are_idempotent() {
    let mode = StartupRendering { software: true };
    let base = "--lang=en --disable-gpu";
    let a = mode.browser_args(base, false);
    assert_eq!(a, "--lang=en --disable-gpu --disable-gpu-compositing");
    assert_eq!(mode.browser_args(&a, false), a);
  }

  #[test]
  fn software_render_covers_manager_recovery_and_account_proxy_args() {
    let enabled = StartupRendering { software: true };
    let normal = StartupRendering { software: false };
    let manager = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion";
    let account = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required --disk-cache-size=33554432 --media-cache-size=16777216";
    let proxy = format!("{account} --proxy-server=http://127.0.0.1:12222");
    // Initial manager, direct account, proxied account and auth/temp
    // environments use the same append-only helper; no proxy gets replaced.
    for base in [manager, account, &proxy] {
      assert_eq!(normal.browser_args(base, false), base);
      let expected = format!("{base} --disable-gpu --disable-gpu-compositing");
      assert_eq!(enabled.browser_args(base, false), expected);
      assert_eq!(normal.browser_args(base, true), expected);
      assert_eq!(enabled.browser_args(base, true), expected);
    }
  }

  #[test]
  fn software_render_preference_persists_and_is_reversible() {
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("muse-gpu-{}-{nonce}", std::process::id()));
    assert!(!preference(&dir, None).unwrap());
    assert!(!preference(&dir, Some(false)).unwrap());
    let before = StartupRendering::load(&dir).unwrap();
    assert!(preference(&dir, Some(true)).unwrap());
    assert!(preference(&dir, None).unwrap());
    assert_eq!(before.browser_args("base", false), "base");
    let after_restart = StartupRendering::load(&dir).unwrap();
    assert!(after_restart.browser_args("base", false).contains("--disable-gpu"));
    assert!(!preference(&dir, Some(false)).unwrap());
    // The live process keeps the old mode until restart; only disk changed.
    assert!(after_restart.browser_args("base", false).contains("--disable-gpu"));
    assert!(!StartupRendering::load(&dir).unwrap().software);
    fs::remove_dir(dir).unwrap();
  }
}
