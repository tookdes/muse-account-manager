import assert from 'node:assert/strict';
import { readFileSync, existsSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { resolve } from 'node:path';
import { test } from 'node:test';
const root=fileURLToPath(new URL('../',import.meta.url));
const read=p=>readFileSync(resolve(root,p),'utf8');
function files(p) {
  return readdirSync(resolve(root,p),{withFileTypes:true}).flatMap(e=>e.isDirectory()?files(p+'/'+e.name):[p+'/'+e.name]);
}
test('application backend has no collection/upload endpoints or installation tracking ID',()=>{
 const server=files('src-tauri/src').filter(s=>s.endsWith('.rs')).map(read).join('\n');
 for(const token of ['/v1/telemetry/batch','/v1/diagnostics/report','/v1/sponsors/latest','/v1/announcements/latest','/v1/lottery','load_or_create_install_id','record_telemetry_feature','/v1/frontend/latest','/v1/frontend/blobs/','/v1/adapters/latest'])
   assert.equal(server.includes(token),false,token);
});
test('the local manager cannot load an old remotely downloaded frontend or Pro overlay',()=>{
 const files=['src-tauri/build.rs','src-tauri/src/lib.rs','src-tauri/src/extensions.rs','src-tauri/tauri.conf.json','vite.config.ts'];
 for(const p of files) for(const token of ['hotdist','extensions_local','DIEHAO_PRO_PUBLIC_KEY_B64']) assert.equal(read(p).includes(token),false,p+': '+token);
 const ext='src/extensions/index.ts';
 if(existsSync(resolve(root,ext))) assert.doesNotMatch(read(ext), /import\.meta\.glob\s*(?:<[^>]+>\s*)?\(\s*["']\.\/local/);
});
test('no author telemetry, promotion or upstream updater permission in any app capability',()=>{
 const capabilities=files('src-tauri/capabilities').filter(p=>p.endsWith('.json')).map(p=>JSON.parse(read(p)));
 for(const c of capabilities) for(const p of c.permissions??[]) if(typeof p==='string')
    assert.doesNotMatch(p,/^allow-(record-telemetry|submit-diagnostic|get-sponsors|get-announcements|get-current-lottery|apply-frontend-hot-update|download-and-install-update)/);
});

test('unsupported Gemini browser credential collection and dormant IM transport stay absent',()=>{
 const manifest=JSON.parse(read('browser-extension/manifest.json'));
 assert.equal(manifest.permissions.includes('cookies'), false);
 const browser=read('browser-extension/background.js')+read('src-tauri/src/browser_bridge.rs');
 for(const token of ['gemini_poll_login','gemini_open_login','gemini_rpc_result','Network.getAllCookies','chrome.cookies.getAll'])
   assert.equal(browser.includes(token), false, token);
 assert.doesNotMatch(read('src-tauri/src/protocol_gemini.rs'), /mod desktop_browser_login/);
 assert.equal(existsSync(resolve(root,'src-tauri/src/im_channel.rs')), false);
});
