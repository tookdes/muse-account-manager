import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
const root = fileURLToPath(new URL("../", import.meta.url));
const read = path => readFileSync(join(root, path), "utf8");
const lib = read("src-tauri/src/lib.rs");
const renderer = read("src-tauri/src/windows_render.rs");
const platform = read("src-tauri/src/platform.rs");
const lifecycle = read("src-tauri/src/session_manager/webview_lifecycle.rs");
const cookies = read("src-tauri/src/session_manager/accounts_proxy.rs");
const auth = read("src-tauri/src/session_manager/auth_providers.rs");

test("no WebView2 environment-variable dependency; preference precedes native manager builder", () => {
  assert.doesNotMatch(renderer, /(?:std::env::set_var|std::env::var)\(/);
  assert.deepEqual(JSON.parse(read("src-tauri/tauri.conf.json")).app.windows, []);
  const setup = lib.indexOf("windows_render::prepare(&app_data_dir)?");
  assert.ok(setup > 0 && setup < lib.indexOf('WebviewBuilder::new("manager"'));
  assert.match(lib, /windows_manager_webview_args\(sw_mode\)/);
  assert.match(lib, /windows_manager_webview_args\(true\)/);
  assert.match(platform, /pub fn windows_manager_webview_args[\s\S]*?windows_render::browser_args\(/);
});

test("normal and proxied account environments compose their original arguments with the startup render mode", () => {
  assert.match(platform, /windows_render::browser_args\(WINDOWS_DEFAULT_ACCOUNT_BROWSER_ARGS, false\)/);
  assert.match(platform, /format!\(\s*"{WINDOWS_DEFAULT_ACCOUNT_BROWSER_ARGS} --proxy-server=\{\}"[\s\S]*?windows_render::browser_args\(&base, false\)/);
  assert.match(platform, /pub fn with_windows_account_proxy[\s\S]*?additional_browser_args\(&windows_default_account_browser_args\(\)\)[\s\S]*?additional_browser_args\(&windows_proxy_browser_args\(&effective\)\)/);
  // Check the account and cold cookie/probe creation pipelines, even on a
  // non-Windows source-review runner. Dormant providers may be removed later.
  assert.match(lifecycle, /create_windows_account_webview\([\s\S]*?with_windows_account_proxy\(build\(\)/);
  assert.match(cookies, /create_windows_account_webview\([\s\S]*?with_windows_account_proxy\(/);
  assert.doesNotMatch(auth, /additional_browser_args\(platform::WINDOWS_DEFAULT_ACCOUNT_BROWSER_ARGS\)/);
});

test("OAuth popup inherits its opener's existing native environment", () => {
  // Confirmed against Tauri 2.12.6's window_features() and Wry 0.57.2's
  // WebView2 environment creation. Do not substitute an unrelated environment.
  const popup = lifecycle.slice(lifecycle.indexOf("let popup_builder = tauri::WebviewWindowBuilder::new"));
  assert.match(popup, /\.window_features\(features\)/);
  const initialPopupBuilder = popup.slice(0, popup.indexOf("match popup_builder.build()"));
  assert.doesNotMatch(initialPopupBuilder, /\.additional_browser_args\(|\.data_directory\(|\.with_environment\(/);
});
