<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import {Activity, ArrowUpRight, Check, ChevronRight, CircleCheck, CircleHelp, CircleX, Copy, Fingerprint, KeyRound, LayoutGrid, LoaderCircle, LockKeyhole, MessageCircle, Monitor, Play, RefreshCw, ShieldCheck, Smartphone, Unplug, Wifi, X} from 'lucide-vue-next'
import logo from './app.svg'
import Wave from './Wave.vue'

interface Snapshot {
  error:string|null; accounts:string[]; active:number|null; signedIn:boolean
  plan:boolean; waiting:boolean; verified:boolean; welcome:boolean
  models:{id:string;name:string;images:boolean}[]
  model:string; latency:number|null; count:number
  phone:{port:number;running:boolean;address:string;paired:boolean;until:number;code:string|null
    image:string|null;checkOnly:boolean;approvalMs:number|null;modelMs:number|null
    lastCheck:number|null;lastSeen:number|null;lastSuccess:number|null;ready:boolean}
}
const nav=[{title:'概览',icon:LayoutGrid},{title:'ChatGPT',icon:MessageCircle},{title:'iPhone 接入',icon:Smartphone},{title:'隐私与安全',icon:ShieldCheck}]
const page=ref(0), s=ref<Snapshot>(), error=ref(''), busy=ref(''), reply=ref(''), qr=ref(''), address=ref(''), time=ref(0), copied=ref(''), selected=ref(-1)
const modal=ref(''), native=isTauri()
const phone=computed(()=>s.value?.phone)
const paired=computed(()=>phone.value?.paired)
const remaining=computed(()=>Math.max(0,(phone.value?.until||0)-time.value))
const waiting=computed(()=>busy.value==='connect'||s.value?.waiting)
const progress=computed(()=>[s.value?.plan,s.value?.verified,paired.value].filter(Boolean).length)
const steps=computed(()=>[
  {title:'连接 ChatGPT',icon:Fingerprint,sub:s.value?.plan?'订阅已授权':s.value?.signedIn?'已登录，尚未授权使用额度':'通过官方授权使用订阅额度',done:s.value?.plan},
  {title:'验证模型',icon:Activity,sub:s.value?.verified?s.value.model+' · '+s.value.latency+' ms':'发送一条简短的测试请求',done:s.value?.verified},
  {title:'配对 iPhone',icon:Smartphone,sub:paired.value?'已绑定设备':'通过 Shadowrocket 接入 Siri',done:paired.value},
])
const deviceLink=computed(()=>phone.value?.address+'/SiriBridge.sgmodule')
const addressCmd=computed(()=>'tailscale serve --bg '+(phone.value?.port||17841))
const activeModel=computed(()=>s.value?.models.find(m=>m.id===s.value?.model))
const heroTitle=computed(()=>waiting.value?'等待浏览器授权':!s.value?.plan?'连接你的 ChatGPT':!s.value?.verified?'验证订阅连接':!paired.value?'连接你的 iPhone':'SiriBridge 已就绪')
const heroCopy=computed(()=>phone.value?.checkOnly?'仅测连接已开启，手机提问不会使用模型。请在「iPhone 接入」关闭。':waiting.value?'请在系统浏览器中完成登录和授权。':!s.value?.plan?'让 Siri 使用你的 ChatGPT 订阅完成问答和写作。':!s.value.verified?'选择可用模型，确认订阅能完成一次真实请求。':!paired.value?'使用私有网络，将 Siri 请求交给这台 Mac。':'请对 Siri 说「问千问，今天适合读什么书？」')
function go(i:number) { page.value=i; error.value=''; modal.value=''; window.scrollTo(0,0) }
function clock(t:number|null|undefined) {return t?new Date(t*1000).toLocaleTimeString('zh-CN',{hour12:false}):'暂无'}
let ticker:number|undefined, loading=false
async function sync() {
  time.value=Math.floor(Date.now()/1000)
  if(!native||loading)return
  loading=true
  try{
    const next=await invoke<Snapshot>('status')
    if(!s.value||s.value.phone.address!==next.phone.address)address.value=next.phone.address
    if(!s.value||s.value.active!==next.active)selected.value=next.active??-1
    s.value=next
    if(!remaining.value||next.phone.paired)qr.value=''
  }catch{error.value='无法读取本机状态，请重新打开应用。'}
  finally{loading=false}
}
async function action<T=void>(name:string,args?:Record<string,unknown>){
  if(!native){error.value='这是浏览器预览。请在 Mac 上打开 SiriBridge 应用。';return}
  if(busy.value)return
  busy.value=name;error.value=''
  try{return await invoke<T>(name,args)}
  catch(e){error.value=String(e)}
  finally{busy.value='';await sync()}
}
async function login(){
  reply.value=''
  await action('connect',{account:selected.value===-1?null:selected.value})
  if(s.value?.signedIn)page.value=1
}
function hero(){
  if(!s.value?.plan)void login()
  else go(s.value.verified?2:1)
}
async function cancel(){await invoke('cancel_login');await sync()}
async function test(){reply.value='';reply.value=await action<string>('test_plan')||''}
async function checkNetwork(){
  if(!address.value.trim()){error.value='先填写 Tailscale Serve 地址。';return}
  await action('configure',{address:address.value})
  if(!error.value)await action('check_address')
}
async function copy(v:string){
  try {await navigator.clipboard.writeText(v);copied.value=v;window.setTimeout(()=>{copied.value=''},1800)}
  catch{error.value='请选中文字并按 ⌘C 复制。'}
}
async function decision(kind:string,yes:boolean){
  const id=kind==='image'?phone.value?.image:phone.value?.code
  await action('decide',{kind,id:id||'',yes})
}
async function startPair(){qr.value=await action<string>('pair')||''}
async function confirm(){
  const op=modal.value;modal.value=''
  await action(op);reply.value='';qr.value=''
}
onMounted(()=>{void sync();ticker=window.setInterval(sync,1100)})
onUnmounted(()=>window.clearInterval(ticker))
</script>

<template>
<div class="frame">
  <aside>
    <div data-tauri-drag-region class="handle"></div>
    <div class="brand"><img :src="logo" alt=""> SiriBridge</div>
    <nav><button v-for="(item,i) in nav" :key="i" :class="{active:i===page}" @click="go(i)"><component :is="item.icon" :size="18"/>{{item.title}}</button></nav>
    <div class="railEnd">
      <button class="mutedLink" @click="action('usage')"><ArrowUpRight :size="16"/>管理用量</button>
      <div class="machine"><Monitor :size="19"/><div>此 Mac<small>SiriBridge 0.1.4</small></div></div>
    </div>
  </aside>
  <main :key="page">
    <header data-tauri-drag-region><h1>{{nav[page].title}}</h1><span class="status" :class="{online:phone?.running}"><i/>{{!native?'浏览器预览':phone?.running?'本机服务运行中':s?'本机服务未启动':'正在启动'}}</span></header>
    <div class="content">
      <div v-if="s?.error||error||phone?.running===false" class="notice" role="alert">
        <CircleX :size="17"/><span>{{s?.error||error||'本机端口被占用。请关闭重复启动的 SiriBridge 后重试。'}}</span><button v-if="error" @click="error=''"><X :size="14"/></button>
      </div>
      <template v-if="page===0">
        <section class="hero">
          <Wave/>
          <div class="eyebrow"><span class="spark">✦</span> {{s?.plan?'使用 ChatGPT 订阅':'SiriBridge · 连接助手'}}</div>
          <h2>{{heroTitle}}</h2><p>{{heroCopy}}</p>
          <button v-if="waiting" class="dark" @click="cancel"><LoaderCircle class="spin"/>取消登录</button>
          <button v-else class="dark" :disabled="!!busy" @click="hero">{{!s?.plan?'Continue with ChatGPT':s?.verified?'iPhone 接入':'选择模型并验证'}}<ChevronRight/></button>
        </section>
        <div class="sectionHead"><h3>接入进度</h3><span>{{progress}} / 3 已完成</span></div>
        <section class="box rows">
          <button v-for="(step,i) in steps" :key="i" @click="go(i===2?2:1)">
            <span class="tile" :class="'t'+i"><component :is="step.icon" :size="20"/></span>
            <span class="rowName">{{step.title}}<small>{{step.sub}}</small></span>
            <span class="rowState" :class="{ok:step.done}"><CircleCheck v-if="step.done" :size="15"/>{{step.done?'已完成':i===0?'待授权':i===1?'待验证':'待配对'}}</span><ChevronRight :size="16"/>
          </button>
        </section>
        <footer><LockKeyhole :size="14"/>凭证保存在本机钥匙串，默认不记录提问和回答。</footer>
      </template>
      <template v-else-if="page===1">
        <section class="box block">
          <div class="title"><span class="tile t0"><KeyRound/></span><div><h3>ChatGPT 账户</h3><small>{{s?.signedIn?s.plan?'使用 ChatGPT 订阅':'已登录，需单独授权使用订阅':'通过系统浏览器授权，无需填写 API Key'}}</small></div><button class="link end" @click="action('usage')">管理用量 <ArrowUpRight/></button></div>
          <p v-if="!s?.plan">请在 OpenAI 授权页允许 SiriBridge 使用你的 ChatGPT 订阅。实际可用额度和模型由账号决定。</p>
          <div class="line">
            <select v-if="s?.accounts.length" v-model="selected" aria-label="账户"><option v-for="(a,i) in s.accounts" :key="i" :value="i">{{a}}</option><option :value="-1">添加其他账号</option></select>
            <button v-if="waiting" class="dark" @click="cancel"><LoaderCircle class="spin"/>取消登录</button>
            <button v-else class="dark" :disabled="!!busy" @click="login">{{s?.plan&&selected===s.active?'重新授权':'Continue with ChatGPT'}}</button>
            <button v-if="s?.signedIn" class="plain" :disabled="!!busy" @click="modal='disconnect'">退出登录</button>
          </div>
          <p v-if="waiting" class="sub">等待浏览器回调，登录窗口有效期为 5 分钟。</p>
        </section>
        <section class="box block">
          <div class="title"><span class="tile t1"><Activity/></span><div><h3>订阅验证</h3><small>发送固定文字，请模型回复「SiriBridge OK」</small></div>
            <button class="plain end" :disabled="!s?.plan||!!busy" @click="action('refresh_models')"><RefreshCw :class="{spin:busy==='refresh_models'}"/>刷新模型</button>
          </div>
          <div class="line">
            <select aria-label="选择模型" :value="s?.model||''" :disabled="!s?.models.length||!!busy" @change="reply='';action('select_model',{model:($event.target as HTMLSelectElement).value})">
              <option v-if="!s?.models.length" value="">{{s?.plan?'请先刷新模型列表':'授权后可选择模型'}}</option>
              <option v-for="m in s?.models" :value="m.id" :key="m.id">{{m.name}} {{m.images?' · 支持图片':''}}</option>
            </select>
            <button class="primary" :disabled="!s?.plan||!!busy" @click="test"><LoaderCircle v-if="busy==='test_plan'" class="spin"/><Play v-else/>{{busy==='test_plan'?'验证中':'验证订阅'}}</button>
          </div>
          <div v-if="s?.verified" class="success"><CircleCheck/>{{reply||'已完成真实请求'}} · {{s.latency}} ms <button class="link end" @click="go(2)">连接 iPhone <ChevronRight/></button></div>
          <p v-else class="sub">验证会消耗少量订阅额度。达到用量限制时停止，不自动切换至付费 API。</p>
        </section>
        <footer><ShieldCheck :size="15"/>登录凭证仅交给本机 Rust 服务，iPhone 使用独立设备令牌。</footer>
      </template>
      <template v-else-if="page===2">
        <section v-if="!s?.verified" class="gate"><CircleHelp/>请先通过一次订阅验证，再开启手机配对。<button class="link end" @click="go(1)">去验证 <ChevronRight/></button></section>
        <section class="box block">
          <div class="title"><span class="tile t1"><Wifi/></span><div><h3>私有连接</h3><small>{{phone?.ready?'已通过私有地址连接到这台 Mac':'在 Mac 上启动 Tailscale Serve，iPhone 使用小火箭内置的 Tailscale'}}</small></div></div>
          <div class="cmd"><code>{{addressCmd}}</code><button class="link" @click="copy(addressCmd)"><Check v-if="copied===addressCmd"/><Copy v-else/>复制</button></div>
          <div class="line"><input v-model="address" placeholder="https://mini.example.ts.net" aria-label="Tailscale Serve 地址" spellcheck="false" :disabled="paired" @keyup.enter="checkNetwork">
          <button class="plain" :disabled="!!busy||!phone?.running" @click="checkNetwork"><LoaderCircle v-if="busy==='check_address'" class="spin"/>检查连接</button></div>
          <p class="sub">仅供自己的设备使用。请将访问规则限制到这部 iPhone，勿启用公开的 Funnel。</p>
        </section>
        <section class="box block">
          <div class="title"><span class="tile t2"><Smartphone/></span><div><h3>Shadowrocket</h3><small>{{paired?'已配对一部 iPhone':phone?.code?'对照 Siri 提示的六位数，确认是自己的设备':'仅解密千问问答域名。需要在手机上信任自建的本地证书。'}}</small></div>
          <button v-if="paired" class="plain end" @click="modal='unpair'"><Unplug/>撤销配对</button>
          <button v-else-if="remaining" class="plain end" @click="decision('pair',false)">取消 · {{remaining}}s</button>
          <button v-else class="primary end" :disabled="!s?.verified||!phone?.ready||address!==phone.address||!!busy" @click="startPair">开始配对</button>
          </div>
          <div v-if="phone?.code" class="line"><strong class="digits">{{phone.code}}</strong><button class="primary end" @click="decision('pair',true)">确认配对</button></div>
          <div v-else-if="remaining&&qr" class="line qr">
            <img :src="qr" alt="私有模块地址二维码">
            <div><p>将模块地址导入「配置 → 模块」，启用后说「嘿 Siri，问千问，测试配对」。首次问题不会发给模型。</p>
            <code>{{deviceLink}}</code><button class="link" @click="copy(deviceLink)"><Copy/>{{copied===deviceLink?'已复制':'复制模块地址'}}</button></div>
          </div>
          <div v-else-if="paired">
          <p v-if="phone?.checkOnly" class="gate"><ShieldCheck/>仅测连接已开启。用 Siri 向千问提问，Mac 不会调用模型。测试后请关闭。</p>
          <p v-else>手机问答将使用订阅额度。{{activeModel?.images?'识图请点「询问」，在 Mac 确认后等待回答。追问不会复用原图。':'当前模型未声明图片支持。'}}</p>
          <p class="sub">设备校验 {{clock(phone?.lastCheck)}} ・ 最近请求 {{clock(phone?.lastSeen)}} ・ 最近成功 {{clock(phone?.lastSuccess)}}</p>
          <small v-if="phone&&!phone.checkOnly&&(phone.approvalMs!=null||phone.modelMs!=null)">
            <span v-if="phone.approvalMs!=null">等待图片确认 {{(phone.approvalMs/1000).toFixed(1)}} 秒　</span>
            <span v-if="phone.modelMs!=null">模型请求 {{(phone.modelMs/1000).toFixed(1)}} 秒</span>
          </small>
          <div class="line"><button :class="phone?.checkOnly?'primary':'plain'" :disabled="!!busy" :aria-pressed="!!phone?.checkOnly" @click="action('check_only',{enabled:!phone?.checkOnly})"><Activity/>{{phone?.checkOnly?'关闭仅测连接':'仅测连接'}}</button>
          <button class="link end" @click="copy(deviceLink)"><Copy/>{{copied===deviceLink?'已复制':'复制模块地址'}}</button></div></div>
          <p v-else class="sub">完成网络检查后可生成私有模块地址。配对需在 5 分钟内确认。</p>
        </section>
      </template>
      <template v-else>
        <section class="box block">
          <div class="title"><span class="tile t1"><ShieldCheck/></span><h3>数据与权限</h3></div>
          <h4>本机存储</h4><p>授权凭证和配对信息保存在 macOS 钥匙串。手机只保存可撤销的设备令牌。关闭窗口后服务仍在运行，退出应用后停止。</p>
          <h4>发送范围</h4><p>仅处理本轮问题，不保存上下文。问题和经你逐次批准的图片会发送给 OpenAI。服务商按其政策处理数据。</p>
          <h4>手机端解密</h4><p>模块只匹配 prod-yabuli.qianwen.com 的问答路径，无法阻止脚本未运行、模块失效或未匹配时系统直接访问千问。</p>
          <h4>订阅和计费</h4><p>仅供账户本人使用，不提供通用 API。可在 ChatGPT 用量设置中限制应用使用比例，并关闭额外点数消耗。</p>
          <div class="line"><button class="plain" @click="action('usage')">打开用量设置 <ArrowUpRight/></button><span class="sub">本次启动已完成 {{s?.count??0}} 次请求</span></div>
        </section>
      </template>
    </div>
  </main>
  <div v-if="phone?.image||s?.welcome||modal" class="overlay">
    <section role="dialog" aria-modal="true" class="box block dialog">
      <template v-if="phone?.image"><h3>允许发送这张图片？</h3><p>已配对的 iPhone 正在请求识图。确认后将把本次原图及问题发送给 OpenAI。若不是你的请求，请拒绝。</p><div class="line"><button class="plain" @click="decision('image',false)">拒绝</button><button class="primary" @click="decision('image',true)">仅允许这一次</button></div></template>
      <template v-else-if="s?.welcome"><h3>已授权使用 ChatGPT 订阅</h3><p>符合条件的请求会消耗你现有的订阅额度，具体限额与额外点数开关可在 ChatGPT 设置中管理。</p><div class="line"><button class="plain" @click="action('usage')">管理用量</button><button class="primary" :disabled="!!busy" @click="action('welcome_seen')">知道了</button></div></template>
      <template v-else><h3>{{modal==='disconnect'?'退出 ChatGPT？':'撤销设备配对？'}}</h3><p>{{modal==='disconnect'?'清除本机登录凭证并撤销手机配对。保留账号标识用于下次登录。':'原设备令牌将失效，重新使用需要再次配对。'}}</p>
        <div class="line"><button class="plain" @click="modal=''">取消</button><button class="danger" @click="confirm">确认</button></div></template>
    </section>
  </div>
</div>
</template>
