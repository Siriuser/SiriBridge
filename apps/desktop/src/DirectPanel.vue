<script setup lang="ts">
import {computed, onMounted, reactive, ref} from 'vue'
import {invoke} from '@tauri-apps/api/core'
import {ArrowUpRight, Check, Copy, Globe2, RefreshCw, LoaderCircle, ShieldCheck} from 'lucide-vue-next'
export type DirectStatus = {
  enabled:boolean;configured:boolean;listening:boolean;busy:boolean;phase:string;issue:string|null
  lastChecked:number;zone:string;rr:string;publicPort:number;localPort:number;ipv4:string|null
  expires:number;renewAt:number
}
type Preview = {id:string;ip:string;before:string|null;address:string;certificateNeeded:boolean}
const props=defineProps<{status:DirectStatus}>()
const emit=defineEmits<{changed:[]}>()
const f=reactive({zone:props.status.zone,rr:props.status.rr||"siri",publicPort:props.status.publicPort,localPort:props.status.localPort,keyId:"",secret:""})
const lan=ref<string[]>([])
onMounted(async()=>{try{lan.value=await invoke<string[]>('lan_targets')}catch{lan.value=[]}})
const draft=ref<Preview>(), fault=ref(''), work=ref(''), agreed=ref(false), confirm=ref(''),copied=ref(false)
const busy=computed(()=>!!work.value||props.status.busy)
function stamp(t:number){return t?new Date(t*1000).toLocaleString('zh-CN',{hour12:false}):'尚无'}
async function perform(cmd:string, fn:()=>Promise<void>){
  if(busy.value)return
  work.value=cmd;fault.value=''
  try{await fn()}catch(e){fault.value=String(e)}finally{work.value='';emit("changed")}
}
function prepare(){
  void perform('preview',async()=>{
    const promise=invoke<Preview>("direct_preview",{form:{...f},consent:true})
    agreed.value=false
    try{ draft.value=await promise }finally{f.secret="";f.keyId=""}
  })
}
function start(){
  void perform('start',async()=>{
    try{await invoke('direct_enable',{id:draft.value!.id,agree:agreed.value})}
    finally{draft.value=undefined;agreed.value=false}
  })
}
function stop(forget:boolean){
  const name=forget?'forget':'stop'
  if(confirm.value!==name){confirm.value=name;return}
  void perform(name,async()=>{
    await invoke('direct_disable',{forget})
    confirm.value='';draft.value=undefined;agreed.value=false
    f.secret="";f.keyId=""
    if(forget){ f.zone=""; f.rr="siri" }
  })
}
async function policy(){
  if(!/^(?:[a-z0-9-]+\.)+[a-z0-9-]+$/i.test(f.zone)){fault.value="先填写阿里云托管的域名。";return}
  const p={Version:"1",Statement:[{Effect:"Allow",Action:["alidns:DescribeDomainRecords","alidns:AddDomainRecord","alidns:UpdateDomainRecord","alidns:DeleteDomainRecord"],Resource:"acs:alidns:*:*:domain/"+f.zone.toLowerCase()}]}
  try{await navigator.clipboard.writeText(JSON.stringify(p,null,2));copied.value=true;fault.value="";setTimeout(()=>{copied.value=false},2200)}
  catch{fault.value="复制失败，请参照仓库中的公网部署说明。"}
}
</script>
<template>
  <section class="box block">
    <div class="title">
      <span class="tile t1"><Globe2/></span>
      <div><h3>HTTPS 直连</h3><small>{{status.enabled?'手机通过公网域名直连这台 Mac':'由 Mac 更新阿里云解析，自动申请和续期证书'}}</small></div>
      <span v-if="status.enabled" class="end state" :class="{live:status.listening}">{{status.listening?'正在监听':'监听未启动'}}</span>
      <button v-else-if="!draft" :disabled="busy" class="link end" @click="policy"><component :is="copied?Check:Copy"/>{{copied?'策略已复制':'复制 RAM 策略'}}</button>
    </div>
    <div v-if="fault||status.issue" class="notice" role="alert">{{fault||status.issue}}</div>
    <div v-if="busy" class="cmd" role="status"><LoaderCircle class="spin"/>{{status.phase || '正在处理'}}，请保持应用运行。</div>
    <template v-if="status.enabled">
      <dl>
        <div><dt>公网 IPv4</dt><dd>{{status.ipv4||'待更新'}}</dd></div>
        <div><dt>上次同步</dt><dd>{{stamp(status.lastChecked)}}</dd></div>
        <div><dt>计划续期</dt><dd>{{stamp(status.renewAt)}}</dd></div>
        <div><dt>证书到期</dt><dd>{{stamp(status.expires)}}</dd></div>
      </dl>
      <p class="sub" v-if="lan.length">Mac 局域网地址 <code>{{lan.join(" · ")}}</code></p>
      <p class="sub">光猫 TCP {{status.publicPort}} → 小米路由器 → 此 Mac TCP {{status.localPort}}。小米为 AP 时直接转到 Mac。首次配对前请用蜂窝网络扫码检查。</p>
      <div class="line"><button class="plain" :disabled="busy" @click="perform('sync',async()=>{await invoke('direct_sync')})"><RefreshCw/>立即同步</button>
      <button class="link end" :disabled="busy" @click="stop(false)">{{confirm==='stop'?'确认停止监听与更新':'关闭直连'}}</button></div>
      <small v-if="confirm==='stop'">关闭后恢复之前的私网配置。保留直连密钥和配对，不删除云端 DNS 记录。</small>
    </template>
    <form v-else-if="!draft" @submit.prevent="prepare">
      <fieldset :disabled="busy">
        <div class="grid">
          <label>阿里云托管域名<input required v-model.trim="f.zone" placeholder="example.com" autocapitalize="off" spellcheck="false"></label>
          <label>专用主机名<input required v-model.trim="f.rr" placeholder="siri" autocapitalize="off" spellcheck="false"></label>
          <label>公网 HTTPS 端口<input required type="number" min="1" max="65535" v-model.number="f.publicPort"></label>
          <label>Mac 监听端口<input required type="number" min="1024" max="65535" v-model.number="f.localPort"></label>
          <label>RAM AccessKey ID<input type="password" autocomplete="off" :required="!status.configured||!!f.secret" v-model.trim="f.keyId" :placeholder="status.configured?'留空沿用已保存密钥':'仅在此 Mac 上填写'"></label>
          <label>AccessKey Secret<input type="password" autocomplete="off" :required="!status.configured||!!f.keyId" v-model.trim="f.secret" :placeholder="status.configured?'留空沿用已保存密钥':'保存在登录钥匙串'"></label>
        </div>
        <p class="sub">请使用独立子域名，避免与 NAS 重复更新。先在阿里云为专用 RAM 用户授权。策略覆盖填写的域名，请勿使用主账号密钥。</p>
        <p class="sub">预检会向阿里云查记录，ipify 和 AWS Check IP 会看到出口公网 IP。此步骤不会修改 DNS 或开启端口。</p>
        <div class="line">
          <button class="link" v-if="status.configured" type="button" @click="stop(true)">{{confirm==='forget'?'确认移除直连密钥与配对':'移除本机直连配置'}}</button>
          <button type="submit" class="primary end" :disabled="busy">同意并只读预检</button>
        </div>
        <p v-if="confirm==='forget'" class="sub">只移除本机的直连配置、证书及对应配对。阿里云记录和 RAM 密钥请按需在云端处理。</p>
      </fieldset>
    </form>
    <template v-else>
      <div class="cmd"><ShieldCheck/><code>{{draft.address}}</code></div>
      <dl>
        <div><dt>当前 A 记录</dt><dd>{{draft.before||'将新建记录'}}</dd></div>
        <div><dt>检测到的公网 IPv4</dt><dd>{{draft.ip}}</dd></div>
        <div><dt>Mac 监听</dt><dd>TCP {{f.localPort}}</dd></div>
        <div><dt>域名证书</dt><dd>{{draft.certificateNeeded?'申请并自动续期':'沿用并自动续期'}}</dd></div>
      </dl>
      <p class="sub">请核对 IPv4 与光猫 WAN 地址一致。启用后每 5 分钟用 ipify 和 AWS Check IP 检查出口地址，同步 A 记录。使用临时 TXT 验证域名。签发证书会公开域名。首次切换需为此域名配对一次。</p>
      <label class="accept"><input v-model="agreed" :disabled="busy" type="checkbox">我确认此域名和地址，允许更新 DNS、开启 HTTPS 并同意</label>
      <button class="link terms" @click="invoke('subscriber_agreement')">Let’s Encrypt 订户协议 <ArrowUpRight/></button>
      <div class="line"><button class="plain" :disabled="busy" @click="draft=undefined;fault=''">返回修改</button>
        <button class="primary end" :disabled="!agreed||busy" @click="start">启用 HTTPS 直连</button></div>
    </template>
  </section>
</template>
<style scoped>
fieldset{min-width:0;border:none;margin:0;padding:0}
.grid,dl{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:14px 16px}
.grid label{display:grid;gap:7px;font-size:13px;font-weight:500}
.grid input{height:37px;background:#fafaff;border:1px solid #dfdfeb;border-radius:9px;padding:0 12px;font-size:13px;min-width:0;width:100%}
.grid input:focus{outline:2px solid #bfb0ff}
dl{margin:14px 0;background:#f7f7fc;border-radius:12px;padding:16px;gap:16px}
dt{font-size:12px;color:#706e82}dd{font-size:14px;font-weight:550;overflow-wrap:anywhere;margin:5px 0 0;font-variant-numeric:tabular-nums;user-select:text}
.accept{margin-top:18px;display:flex;align-items:center;gap:7px;font-size:13px}
.accept input{width:16px;height:16px;accent-color:#6743de}
.terms{margin:5px 0 0 23px}
.cmd,.notice{margin-bottom:14px}
.state{color:#715322;background:#fff6dc;border-radius:20px;font-size:12px;padding:6px 12px}
.state.live{background:#eef9f6;color:#197b60}
fieldset small,small:last-child:not(.title small){display:block;margin-top:8px;line-height:1.6}
code{overflow-wrap:anywhere;user-select:text}
</style>
