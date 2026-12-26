import { invoke } from "@tauri-apps/api/core";
import type { AccountRecord } from "./types";
type KeywordReply={contains:string;text:string};
type Action = {kind:"reply";contains:string;text:string}|{kind:"site";host:string}|{kind:"conversation";reply:KeywordReply|null;approve:boolean};
type Rule = {id:string;account:string;sessions:string[];enabled:boolean;manualRearm?:boolean;action:Action};
type Session = {id:string;title:string;primary:boolean};
type View={config:{version:number;rules:Rule[]};status:Record<string,string>;global_approve?:boolean;diagnostics?:Record<string,string[]>};
const esc=(s:string)=>s.replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]!));
const button=(id:string,label:string,disabled=false)=>'<button type="button" class="btn" id="'+id+'" '+(disabled?"disabled":"")+'>'+label+'</button>';
export class RuleEditor{
  private account:string; private rows:Session[]=[]; private generation=0; private view:View|null=null;
  private ready=false;private saving=false; private message="";private loading=false;private dirty=false;
  private editId="";private sids=new Set<string>();private replyOn=false;private approveOn=false;private manualRearm=false;private legacyHost="";
  private needle="";private text="";private enabled=false;
  constructor(private accounts:AccountRecord[],private draw:()=>void){
    this.accounts=accounts.filter(a=>a.providerId==="muse");this.account=this.accounts[0]?.uuid||"";
  }
  async open(){
    try{this.view=await invoke<View>("get_muse_chat_rules");this.ready=true;await this.sessions()}
    catch(e){this.message=String(e)}this.draw();
  }
  private async sessions(){
    const gen=++this.generation,a=this.account;this.rows=[];this.loading=!!a;this.message="";this.draw();
    if(!a)return;
    try{const rows=await invoke<Session[]>("list_muse_rule_sessions",{account:a});if(gen===this.generation)this.rows=rows;}
    catch(e){if(gen===this.generation)this.message=String(e)}
    finally{if(gen===this.generation){this.loading=false;this.draw()}}
  }
  private reset(){this.editId="";this.sids.clear();this.needle="";this.text="";this.legacyHost="";this.replyOn=false;this.approveOn=false;this.manualRearm=false;this.enabled=false;this.dirty=false}
  private async persist(rules:Rule[]){
    if(!this.view||this.saving)return;this.saving=true;this.message="";this.draw();
    try{this.view=await invoke<View>("save_muse_chat_rules",{rules,version:this.view.config.version});this.reset();this.message="已保存，已启用的规则将从新消息开始监听。"}
    catch(e){this.message=String(e)}finally{this.saving=false;this.draw()}
  }
  html(){
    const rs=this.view?.config.rules.filter(r=>r.account===this.account)||[];
    const names=new Map(this.rows.map(s=>[s.id,(s.primary?"主聊天：":"")+s.title]));
    const checked=(b:boolean)=>b?" checked":"", disabled=!this.ready||this.saving;
    const describe=(a:Action)=>{
      if(a.kind==="site")return "旧版仅本次访问 "+esc(a.host);
      const r=a.kind==="reply"?a:a.reply;
      const parts:string[]=[];
      if(r)parts.push("包含「"+esc(r.contains)+"」回复「"+esc(r.text)+"」");
      if(a.kind==="conversation"&&a.approve)parts.push("自动审批（普通只读操作）");
      return parts.join(" · ");
    };
    return '<div class="modal-card settings-modal muse-rules-modal"><h3>会话规则</h3><div class="modal-body"><p class="modal-hint">只监听所选账号的已选聊天。主聊天需单独勾选；旧消息不触发，关闭程序或移动端被暂停时不工作。</p>'+
      '<label>账号 <select id="mr-account">'+this.accounts.map(a=>'<option value="'+esc(a.uuid)+'" '+(this.account===a.uuid?'selected':'')+'>'+esc(a.alias||a.uuid)+'</option>').join("")+'</select></label> '+
      button("mr-refresh","刷新会话 / 状态",disabled||this.loading)+'<p class="modal-hint">'+esc(this.view?.status[this.account]||"此账号暂无运行状态")+'</p>'+
      '<p class="modal-hint">'+(this.view?.global_approve?"全局自动审批已开启：它仍覆盖其他会话，原有全局策略不变；与本规则按原生卡片 ID 去重。":"全局自动审批未开启；本规则只作用于下方明确选中的会话。")+'</p>'+
      ((this.view?.diagnostics?.[this.account]?.length??0)>0?'<details><summary>待人工卡片诊断（只显示脱敏结构）</summary><pre style="white-space:pre-wrap;overflow-wrap:anywhere">'+esc(this.view!.diagnostics![this.account].map((x,i)=>(i+1)+'. '+x).join("\n"))+'</pre></details>':'')+
      rs.map((r,i)=>'<div class="setting-row"><span><b>'+(r.enabled?"启用":"停用")+'</b> · '+describe(r.action)+'<br><small>'+r.sessions.map(s=>esc(names.get(s)||s)).join("、")+'</small></span><span>'+button("mr-edit-"+i,"编辑",disabled)+button("mr-del-"+i,"删除",disabled)+'</span></div>').join("")+
      '<fieldset '+(disabled?"disabled":"")+'><legend>'+(this.editId?"编辑规则":"新增规则")+'</legend>'+
      '<p>应用于以下聊天（可多选）</p><div class="mr-sessions">'+this.rows.map(s=>'<label><input type="checkbox" data-mr-sid="'+esc(s.id)+'"'+checked(this.sids.has(s.id))+'/> '+(s.primary?"主聊天 · ":"旁聊 · ")+esc(s.title)+'</label>').join("")+
      [...this.sids].filter(s=>!names.has(s)).map(s=>'<label><input type="checkbox" data-mr-sid="'+esc(s)+'" checked/> 未列出的已选会话：'+esc(s)+'</label>').join("")+
      (!this.rows.length?'<small>'+(this.loading?"正在读取会话…":"未读到会话，不会默认选择主聊天。")+'</small>':'')+'</div>'+
      (this.legacyHost?'<p class="modal-hint">旧版授权：'+esc(this.legacyHost)+'。不勾选新动作便保留旧规则；勾选后以新动作替换，绝不会自动扩大授权。</p>':'')+
      '<label><input type="checkbox" id="mr-reply"'+checked(this.replyOn)+'/> 自动回复</label>'+
      (this.replyOn?'<label>消息包含 <input id="mr-needle" value="'+esc(this.needle)+'" maxlength="512"/></label><label>原样回复 <textarea id="mr-text" rows="2">'+esc(this.text)+'</textarea></label><small>区分大小写。同一消息只回一次。默认同一聊天无人插话时，5 分钟最多回一次、每小时最多 4 次；冷却期间的消息不补发。</small><label><input type="checkbox" id="mr-manual-rearm"'+checked(this.manualRearm)+'/> 每次必须等我发言才再次自动回复</label>':'')+
      '<label><input type="checkbox" id="mr-approve"'+checked(this.approveOn)+'/> 自动审批</label>'+
      '<small>适用于协议能明确识别的普通只读操作及单次允许卡片，不需要填写域名。下单、支付、凭据、上传/写入删除或无法识别的内联卡片仍由你确认。</small>'+
      '<label><input type="checkbox" id="mr-enabled"'+checked(this.enabled)+'/> 启用这条规则</label></fieldset>'+
      '<p role="status">'+esc(this.message)+'</p></div><div class="modal-actions">'+button("modal-cancel-btn","返回",this.saving)+(this.editId?button("mr-clear","取消编辑",this.saving):'')+button("mr-save","保存此规则",disabled||!this.account)+'</div></div>';
  }
  bind(){
    const el=<T extends HTMLElement>(id:string)=>document.getElementById(id) as T|null;
    const rs=this.view?.config.rules.filter(r=>r.account===this.account)||[];
    const click=(id:string,fn:()=>void)=>el(id)?.addEventListener("click",fn);
    const discard=()=>!this.dirty||window.confirm("放弃当前未保存的编辑？");
    el<HTMLSelectElement>("mr-account")?.addEventListener("change",e=>{const s=e.target as HTMLSelectElement;if(!discard()){s.value=this.account;return}this.account=s.value;this.reset();void this.sessions()});
    click("mr-refresh",()=>{if(discard()){this.reset();void this.open()}});click("mr-clear",()=>{this.reset();this.draw()});
    rs.forEach((r,i)=>{
      click("mr-edit-"+i,()=>{if(!discard())return;this.reset();this.editId=r.id;this.sids=new Set(r.sessions);this.enabled=r.enabled;this.manualRearm=r.manualRearm===true;if(r.action.kind==="site"){this.legacyHost=r.action.host}else{const reply=r.action.kind==="reply"?r.action:r.action.reply;this.replyOn=!!reply;if(reply){this.needle=reply.contains;this.text=reply.text}this.approveOn=r.action.kind==="conversation"&&r.action.approve}this.draw()});
      click("mr-del-"+i,()=>{if(this.view&&window.confirm("删除这条规则？"))void this.persist(this.view.config.rules.filter(o=>o.id!==r.id))});
    });
    document.querySelectorAll<HTMLInputElement>("[data-mr-sid]").forEach(input=>input.addEventListener("change",()=>{const id=input.dataset.mrSid!;if(input.checked)this.sids.add(id);else this.sids.delete(id);this.dirty=true}));
    el<HTMLInputElement>("mr-reply")?.addEventListener("change",e=>{this.replyOn=(e.target as HTMLInputElement).checked;this.dirty=true;this.draw()});
    el<HTMLInputElement>("mr-approve")?.addEventListener("change",e=>{this.approveOn=(e.target as HTMLInputElement).checked;this.dirty=true;this.draw()});
    for(const [id,k] of [["mr-needle","needle"],["mr-text","text"]] as const){el<HTMLInputElement>(id)?.addEventListener("input",e=>{this[k]=(e.target as HTMLInputElement).value;this.dirty=true})}
    el<HTMLInputElement>("mr-manual-rearm")?.addEventListener("change",e=>{this.manualRearm=(e.target as HTMLInputElement).checked;this.dirty=true});
    el<HTMLInputElement>("mr-enabled")?.addEventListener("change",e=>{this.enabled=(e.target as HTMLInputElement).checked;this.dirty=true});
    click("mr-save",()=>{if(!this.view||!this.account)return;
      if(!this.sids.size||(!this.replyOn&&!this.approveOn&&!this.legacyHost)||(this.replyOn&&(!this.needle.trim()||!this.text.trim()))){this.message="请选择会话和动作，并填全回复参数。";this.draw();return}
      const action:Action=!this.replyOn&&!this.approveOn?{kind:"site",host:this.legacyHost}:this.replyOn&&!this.approveOn?{kind:"reply",contains:this.needle,text:this.text}:{kind:"conversation",reply:this.replyOn?{contains:this.needle,text:this.text}:null,approve:this.approveOn};
      const id=this.editId||crypto.randomUUID();const r={id,account:this.account,sessions:[...this.sids],enabled:this.enabled,manualRearm:this.replyOn && this.manualRearm,action};
      const old=this.view.config.rules;void this.persist(this.editId?old.map(o=>o.id===id?r:o):[...old,r]);
    });
  }
}
