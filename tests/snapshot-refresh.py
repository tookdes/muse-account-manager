"""Reproduce out-of-order Tauri event and IPC completion with synthetic data.

Build the UI before running this test. E.g.
CHROMIUM_BINARY=/usr/bin/chromium python tests/snapshot-refresh.py
"""
import os
import threading
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from playwright.sync_api import sync_playwright


class Static(SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


root = Path(__file__).resolve().parents[1]
server = ThreadingHTTPServer(("127.0.0.1", 0), partial(Static, directory=str(root / "dist")))
threading.Thread(target=server.serve_forever, daemon=True).start()

fixture = r"""
() => {
  const callbacks = new Map(), listeners = new Map();
  let callbackId = 0;
  const provider = {id:"muse",name:"Muse",shortName:"Muse",enabled:true,statusText:"",
    entryUrl:"",homepageUrl:"",callbackOrigins:[],verifiedMethods:[]};
  const a = {providerId:"muse",uuid:"00000000-0000-4000-8000-000000000001"};
  const b = {providerId:"muse",uuid:"00000000-0000-4000-8000-000000000002"};
  const account = (key, name, quota) => ({...key,alias:name,createdAtMs:1,autoAlias:false,
    authState:"authenticated",quotaText:"quota "+quota,quotaPercent:quota,quotaDetail:null,
    cookieSessionOnly:false,cookieExpiresAtMs:null,avatarUrl:null,proxyUrl:null,timezone:null});
  const state = {platform:"windows", providers:[provider],
    accounts:[account(a,"Account A",20),account(b,"Account B",30)],
    selectedProviderId:"muse",activeAccount:a,switchingAccount:null,warmAccounts:[a],
    lastCommitted:a,pendingCleanup:[],conflicts:[],notice:null,modalActive:false,
    settings:{minimizeToTray:false,globalShortcut:"",autoApprove:false,isolateSameProxyKeepAlive:false,silentSyncIntervalMins:15},
    groupChats:[], cueDirectChats:[], externalAgents:[], proxyPools:[], activeGroupId:null,
    globalShortcutActive:false,globalShortcutError:null,theme:"system",stateVersion:1};
  const switching = {...state,stateVersion:2,activeAccount:null,switchingAccount:b};
  const settled = {...state,stateVersion:3,activeAccount:b,switchingAccount:null,
    warmAccounts:[a,b],accounts:[account(a,"Account A",20),account(b,"Account B",79)]};
  window.calls = [];
  window.emitSnapshot = which => {
    const handler = callbacks.get(listeners.get("manager-state-changed"));
    handler({event:"manager-state-changed",id:1,payload:which === "null" ? null : structuredClone(which === "older" ? switching : settled)});
  };
  window.__TAURI_INTERNALS__ = {
    metadata:{currentWebview:{label:"manager"},currentWindow:{label:"main"}},
    transformCallback: cb => {callbacks.set(++callbackId,cb);return callbackId;},
    unregisterCallback: id => callbacks.delete(id),
    convertFileSrc: x => x,
    invoke: async (cmd,args={}) => {
      window.calls.push([cmd,args]);
      if(cmd==="plugin:event|listen") {listeners.set(args.event,args.handler);return callbackId;}
      if(cmd==="get_manager_state") return structuredClone(state);
      if(cmd==="switch_account") {
        return new Promise(resolve => window.finishSwitch = () => resolve(structuredClone(switching)));
      }
      if(cmd==="software_render_preference") return false;
      if(cmd==="get_singbox_executable_path") return {configuredPath:"",resolvedPath:null,error:null};
      if(cmd==="check_accounts_proxy_health") return [];
      return null;
    }
  };
}
"""

try:
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.environ.get("CHROMIUM_BINARY") or None, args=["--no-sandbox"])
        page = browser.new_page(viewport={"width":1200,"height":820})
        errors = []
        page.on("pageerror", lambda err: errors.append(str(err)))
        page.add_init_script("("+fixture+")()")
        base = f"http://127.0.0.1:{server.server_port}/"
        page.route("**/*", lambda route: route.continue_() if route.request.url.startswith(base) else route.abort())
        page.goto(base)
        page.wait_for_function("window.calls.some(x=>x[0]==='mark_manager_ui_painted')", timeout=8000)
        assert page.locator(".wx-stage-title").inner_text() == "Account A"
        page.locator('[data-switch-uuid="00000000-0000-4000-8000-000000000002"]').first.click()
        page.wait_for_function("typeof window.finishSwitch === 'function'")
        page.evaluate("window.emitSnapshot('settled')")
        assert page.locator(".wx-stage-title").inner_text() == "Account B"
        assert page.locator(".wx-stage-quota-pill").inner_text() == "quota 79"
        page.evaluate("window.finishSwitch()")
        page.evaluate("new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))")
        # A delayed IPC response with older state must NOT restore switching UI or stale quota.
        assert page.locator(".wx-stage-title").count() == 1, "older command completion removed the settled webview stage"
        assert page.locator(".wx-stage-title").inner_text() == "Account B"
        assert page.locator(".wx-stage-quota-pill").inner_text() == "quota 79"
        page.evaluate("window.emitSnapshot('older')")
        assert page.locator(".wx-stage-quota-pill").inner_text() == "quota 79"
        # Unexpected null event payloads must not replace valid manager state.
        page.evaluate("window.emitSnapshot('null')")
        assert page.locator(".wx-stage-quota-pill").inner_text() == "quota 79"
        # Let the existing 80 ms startup layout sync finish first.
        page.wait_for_timeout(150)
        count_layout_calls = "window.calls.filter(([cmd])=>cmd==='set_desktop_left_pane_width').length"
        baseline = page.evaluate(count_layout_calls)
        page.evaluate("""() => {
          window.originalWidth = window.innerWidth;
          Object.defineProperty(document,"visibilityState",{configurable:true,value:"hidden"});
          Object.defineProperty(window,"innerWidth",{configurable:true,value:150});
          window.dispatchEvent(new Event("resize"));
        }""")
        page.evaluate("new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))")
        assert page.evaluate(count_layout_calls) == baseline, "hidden/tiny viewport published invalid native layout"
        page.evaluate("""() => {
          Object.defineProperty(document,"visibilityState",{configurable:true,value:"visible"});
          Object.defineProperty(window,"innerWidth",{configurable:true,value:window.originalWidth});
          document.dispatchEvent(new Event("visibilitychange"));
        }""")
        page.wait_for_function(f"{count_layout_calls} > {baseline}")
        args = page.evaluate("window.calls.filter(([cmd])=>cmd==='set_desktop_left_pane_width').at(-1)[1]")
        assert args["viewportWidth"] == 1200 and args["viewportHeight"] == 820, args
        assert not errors, errors
        print("out-of-order account switch and visibility/layout recovery: OK")
        browser.close()
finally:
    server.shutdown()
