// Local preference for every Windows WebView2 environment in this process,
// including child account views. Do not sync it or mutate OS-wide policy.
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

fn software_args(existing: &str) -> String {
  let mut args = existing.to_owned();
  for switch in ["--disable-gpu", "--disable-gpu-compositing"] {
    if !existing.split_ascii_whitespace().any(|s| s == switch) {
      if !args.is_empty() { args.push(' '); }
      args.push_str(switch);
    }
  }
  args
}

#[cfg(windows)]
pub fn prepare(dir: &Path) -> io::Result<()> {
  if preference(dir, None)? {
    let key = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";
    let args = std::env::var(key).unwrap_or_default();
    std::env::set_var(key, software_args(&args));
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn software_render_switches_keep_other_flags_and_are_idempotent() {
    let a = software_args("--lang=en --disable-gpu");
    assert_eq!(a, "--lang=en --disable-gpu --disable-gpu-compositing");
    assert_eq!(software_args(&a), a);
  }
  #[test]
  fn software_render_preference_persists_and_is_reversible() {
    let dir = std::env::temp_dir().join(format!("muse-gpu-{}", uuid::Uuid::new_v4().simple()));
    assert!(!preference(&dir, None).unwrap());
    assert!(!preference(&dir, Some(false)).unwrap());
    assert!(preference(&dir, Some(true)).unwrap());
    assert!(preference(&dir, None).unwrap());
    assert!(!preference(&dir, Some(false)).unwrap());
    fs::remove_dir(dir).unwrap();
  }
}
