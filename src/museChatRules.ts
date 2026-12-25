import { invoke } from "@tauri-apps/api/core";
import type { AccountRecord } from "./types";
type Action = {kind:"reply";contains:string;text:string}|{kind:"site";host:string};
type Rule = {id:string;account:string;sessions:string[];enabled:boolean;action:Action};
type Session = {id:string;title:string;primary:boolean};
type View={config:{version:number;rules:Rule[]};status:Record<string,string>};
const esc=(s:string)=>s.replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]!));
const button=(id:string,label:string,disabled=false)=>'<button type="button" class="btn" id="'+id+'" '+(disabled?"disabled":"")+'>'+label+'</button>';
export class RuleEditor{
  private account:string; private rows:Session[]=[]; private generation=0; private view:View|null=null;
  private ready=false;private saving=false; private message="";private loading=false;private dirty=false;
  private editId="";private sids=new Set<string>();private kind:"reply"|"site"="reply";
  private needle="";private text="";private host="";private enabled=false;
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
  private reset(){this.editId="";this.sids.clear();this.needle="";this.text="";this.host="";this.kind="reply";this.enabled=false;this.dirty=false}
  private async persist(rules:Rule[]){
    if(!this.view||this.saving)return;this.saving=true;this.message="";this.draw();
    try{this.view=await invoke<View>("save_muse_chat_rules",{rules,version:this.view.config.version});this.reset();this.message="已保存，已启用的规则将从新消息开始监听。"}
    catch(e){this.message=String(e)}finally{this.saving=false;this.draw()}
  }
  html(){
    const rs=this.view?.config.rules.filter(r=>r.account===this.account)||[];
    const names=new Map(this.rows.map(s=>[s.id,(s.primary?"主聊天：":"")+s.title]));
    const checked=(b:boolean)=>b?" checked":"", disabled=!this.ready||this.saving;
    return '<div class="modal-card settings-modal muse-rules-modal"><h3>会话规则</h3><div class="modal-body"><p class="modal-hint">只监听所选账号的已选聊天。主聊天需单独勾选；旧消息不触发，关闭程序或移动端被暂停时不工作。</p>'+
      '<label>账号 <select id="mr-account">'+this.accounts.map(a=>'<option value="'+esc(a.uuid)+'" '+(this.account===a.uuid?'selected':'')+'>'+esc(a.alias||a.uuid)+'</option>').join("")+'</select></label> '+
      button("mr-refresh","刷新会话 / 状态",disabled||this.loading)+'<p class="modal-hint">'+esc(this.view?.status[this.account]||"此账号暂无运行状态")+'</p>'+
      rs.map((r,i)=>'<div class="setting-row"><span><b>'+(r.enabled?"启用":"停用")+'</b> · '+(r.action.kind==="reply"?"包含「"+esc(r.action.contains)+"」回复「"+esc(r.action.text)+"」":"仅本次访问 "+esc(r.action.host))+'<br><small>'+r.sessions.map(s=>esc(names.get(s)||s)).join("、")+'</small></span><span>'+button("mr-edit-"+i,"编辑",disabled)+button("mr-del-"+i,"删除",disabled)+'</span></div>').join("")+
      '<fieldset '+(disabled?"disabled":"")+'><legend>'+(this.editId?"编辑规则":"新增规则")+'</legend>'+
      '<p>应用于以下聊天（可多选）</p><div class="mr-sessions">'+this.rows.map(s=>'<label><input type="checkbox" data-mr-sid="'+esc(s.id)+'"'+checked(this.sids.has(s.id))+'/> '+(s.primary?"主聊天 · ":"旁聊 · ")+esc(s.title)+'</label>').join("")+
      [...this.sids].filter(s=>!names.has(s)).map(s=>'<label><input type="checkbox" data-mr-sid="'+esc(s)+'" checked/> 未列出的已选会话：'+esc(s)+'</label>').join("")+
      (!this.rows.length?'<small>'+(this.loading?"正在读取会话…":"未读到会话，不会默认选择主聊天。")+'</small>':'')+'</div>'+
      '<label>动作 <select id="mr-kind"><option value="reply">关键词回复</option><option value="site" '+(this.kind==="site"?"selected":"")+'>指定站点 · 仅允许本次访问</option></select></label>'+
      (this.kind==="reply"?'<label>消息包含 <input id="mr-needle" value="'+esc(this.needle)+'" maxlength="512"/></label><label>原样回复 <textarea id="mr-text" rows="2">'+esc(this.text)+'</textarea></label><small>区分大小写。多条命中按列表顺序取第一条；每个聊天自动回复一次后，需收到新的人工消息才能再次触发，避免循环。</small>':
      '<label>准确域名 <input id="mr-host" placeholder="shop.example.com" value="'+esc(this.host)+'"/></label><small>只允许此域名明确的 HTTPS GET/HEAD 单次访问，不是下单或支付授权。未识别的卡片、凭据请求和购买确认仍手动处理。</small>')+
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
      click("mr-edit-"+i,()=>{if(!discard())return;this.reset();this.editId=r.id;this.sids=new Set(r.sessions);this.kind=r.action.kind;this.enabled=r.enabled;if(r.action.kind==="reply"){this.needle=r.action.contains;this.text=r.action.text}else this.host=r.action.host;this.draw()});
      click("mr-del-"+i,()=>{if(this.view&&window.confirm("删除这条规则？"))void this.persist(this.view.config.rules.filter(o=>o.id!==r.id))});
    });
    document.querySelectorAll<HTMLInputElement>("[data-mr-sid]").forEach(input=>input.addEventListener("change",()=>{const id=input.dataset.mrSid!;if(input.checked)this.sids.add(id);else this.sids.delete(id);this.dirty=true}));
    el<HTMLSelectElement>("mr-kind")?.addEventListener("change",e=>{this.kind=(e.target as HTMLSelectElement).value==="site"?"site":"reply";this.dirty=true;this.draw()});
    for(const [id,k] of [["mr-needle","needle"],["mr-text","text"],["mr-host","host"]] as const){el<HTMLInputElement>(id)?.addEventListener("input",e=>{this[k]=(e.target as HTMLInputElement).value;this.dirty=true})}
    el<HTMLInputElement>("mr-enabled")?.addEventListener("change",e=>{this.enabled=(e.target as HTMLInputElement).checked;this.dirty=true});
    click("mr-save",()=>{if(!this.view||!this.account)return;
      const action:Action=this.kind==="reply"?{kind:"reply",contains:this.needle,text:this.text}:{kind:"site",host:this.host.trim().toLowerCase()};
      if(!this.sids.size||(action.kind==="reply"&&(!action.contains.trim()||!action.text.trim()))||(action.kind==="site"&&!action.host)){this.message="请选择会话并填全动作参数。";this.draw();return}
      const id=this.editId||crypto.randomUUID();const r={id,account:this.account,sessions:[...this.sids],enabled:this.enabled,action};
      const old=this.view.config.rules;void this.persist(this.editId?old.map(o=>o.id===id?r:o):[...old,r]);
    });
  }
}
