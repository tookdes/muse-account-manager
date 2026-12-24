"""Smoke test built UI on real Chromium with synthetic Tauri IPC, without any accounts/network.
pip install playwright; CHROMIUM_BINARY=/usr/bin/chromium python tests/classic-ui-smoke.py
"""
import os
import threading
from functools import partial
from pathlib import Path
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from playwright.sync_api import sync_playwright

class Static(SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass
root = Path(__file__).resolve().parents[1]
server = ThreadingHTTPServer(("127.0.0.1", 0), partial(Static, directory=str(root / "dist")))
threading.Thread(target=server.serve_forever, daemon=True).start()
fixture = r"""
() => {
window.calls = [];
const platform = "__PLATFORM__";
const info = {id:"muse",name:"Muse",shortName:"Muse",enabled:true,statusText:"",entryUrl:"",homepageUrl:"",callbackOrigins:[],verifiedMethods:[]};
const state = {platform, providers:[info], accounts:[], selectedProviderId:"muse",activeAccount:null,
 switchingAccount:null,warmAccounts:[],lastCommitted:null,pendingCleanup:[],conflicts:[], notice:null,modalActive:false,
 settings:{minimizeToTray:false,globalShortcut:"",autoApprove:false,isolateSameProxyKeepAlive:false,silentSyncIntervalMins:15},
 groupChats:[],cueDirectChats:[],externalAgents:[],proxyPools:[],activeGroupId:null,globalShortcutActive:false,
 globalShortcutError:null,theme:"system", stateVersion:1};
const sb={configuredPath:"",resolvedPath:"C:/Tools/sing-box.exe",error:null};
window.__TAURI_INTERNALS__ = {
 metadata:{currentWebview:{label:"manager"},currentWindow:{label:"main"}},
 transformCallback:()=>1, unregisterCallback:()=>{}, convertFileSrc:x=>x,
 invoke: async (cmd,args={})=>{
   window.calls.push([cmd,args]); if(cmd==="get_manager_state") return state;
   if(cmd==="software_render_preference") return args.enabled ?? false;
   if(cmd==="get_singbox_executable_path") return sb;
   if(cmd==="pick_singbox_executable_path") return "C:/my tools/sing-box.exe";
   if(cmd==="set_singbox_executable_path") return {...sb,configuredPath:args.path,resolvedPath:args.path};
   if(cmd==="set_modal_active") return state;
   if(cmd==="plugin:event|listen") return 42;
   return null;
 }
};
}
"""
try:
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.environ.get("CHROMIUM_BINARY") or None, args=["--no-sandbox"])
        for platform, width in [("windows", 1200), ("ios", 390)]:
            page = browser.new_page(viewport={"width":width,"height":820})
            page.on("pageerror", lambda e: print("JS error:",e))
            page.add_init_script("("+fixture.replace("__PLATFORM__",platform)+")()")
            page.route("**/*",lambda route: route.continue_() if route.request.url.startswith(f"http://127.0.0.1:{server.server_port}/") else route.abort())
            page.goto(f"http://127.0.0.1:{server.server_port}/")
            page.wait_for_function("window.calls.some(x=>x[0]==='mark_manager_ui_painted')",timeout=8000)
            if platform=="windows":
                page.locator("#settings-btn").click(timeout=2500)
                page.locator("#muse-software-render").check()
                page.wait_for_function("window.calls.some(([c,p])=>c==='software_render_preference'&&p.enabled===true)")
                page.locator('[data-settings-tab="network"]').click()
                page.locator("#browse-singbox-path").click()
                assert page.locator("#singbox-path").input_value()=="C:/my tools/sing-box.exe"
                page.locator("#save-singbox-path").click()
                page.wait_for_function("window.calls.some(([c,p])=>c==='set_singbox_executable_path'&&p.path==='C:/my tools/sing-box.exe')")
                assert not page.locator('[data-settings-tab="integrations"]').count()
            else:
                assert not page.locator("#muse-software-render").count()
            calls=[x[0] for x in page.evaluate("window.calls")]
            assert not set(calls).intersection({"get_sponsors","get_announcements","record_telemetry_feature","check_for_updates","get_im_channel_statuses"})
            print(platform, "classic UI OK", calls)
            page.close()
        browser.close()
finally:
    server.shutdown()
