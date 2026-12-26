import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
const source=path=>readFileSync(new URL('../'+path,import.meta.url),'utf8');

test('modal IPC is a unit acknowledgement, not a manager snapshot',()=>{
 const native=source('src-tauri/src/lib.rs');
 assert.match(native,/async fn set_modal_active\([\s\S]*?\) -> Result<\(\), String>/);
 const manager=source('src/main.ts');
 assert.match(manager,/await invoke<void>\("set_modal_active"/);
 assert.doesNotMatch(manager,/invoke<ManagerSnapshot>\("set_modal_active"/);
 assert.match(source('tests/classic-ui-smoke.py'),/if\(cmd==="set_modal_active"\) return null/);
});

test('null snapshots cannot overwrite manager state or dereference stateVersion',()=>{
 const manager=source('src/main.ts');
 assert.match(manager,/function isSnapshotNewerOrEqual\(next: ManagerSnapshot \| null \| undefined\): boolean \{\s*if \(!next\) return false;/);
 assert.match(manager,/function newestSnapshot\(next: ManagerSnapshot \| null \| undefined\): ManagerSnapshot \{[\s\S]*?if \(!next\) \{\s*if \(snapshot\) return snapshot;\s*throw new Error\("Missing initial manager snapshot"\);/);
 assert.match(manager,/if \(!isSnapshotNewerOrEqual\(nextSnapshot\)\) return;/);
});

test('reply worker has no cooldown or count gate on distinct new assistant messages',()=>{
 const ledger=source('src-tauri/src/chat_rules.rs');
 const worker=source('src-tauri/src/session_manager/chat_automation.rs');
 assert.match(ledger,/PRIMARY KEY\(account,sid,kind,event\)/);
 assert.match(ledger,/INSERT OR IGNORE INTO claims/);
 assert.match(ledger,/if manual_only && fenced\(&t, account, sid\)\?/);
 assert.doesNotMatch(ledger,/(?:fn wait_seconds|(?:INSERT|SELECT|UPDATE|DELETE)[^"\n]*reply_windows|BEGIN IMMEDIATE;\s*INSERT OR IGNORE INTO reply_windows)/);
 assert.doesNotMatch(worker,/reply冷却|回复冷却|wait_seconds|let mut proposed/);
 assert.match(worker,/for e in events \{[\s\S]*?if !e.complete \{\s*continue;[\s\S]*?if e.user \{[\s\S]*?continue;[\s\S]*?\.rule_claim\([\s\S]*?&e.ids\[0\]/);
 assert.match(source('src/museChatRules.ts'),/不设冷却时间或次数上限/);
});
