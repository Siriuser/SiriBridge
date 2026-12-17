<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import {Activity, ArrowUpRight, Check, ChevronRight, CircleCheck, CircleHelp, CircleX, Copy, Fingerprint, KeyRound, LayoutGrid, LoaderCircle, LockKeyhole, MessageCircle, Monitor, Play, RefreshCw, ShieldCheck, Smartphone, Unplug, Wifi, X} from 'lucide-vue-next'
import logo from './app.svg'
import ServerSettings from './ServerSettings.vue'
import type { DdnsStatus } from './DdnsPanel.vue'
import DirectPanel, {type DirectStatus} from './DirectPanel.vue'
import {SlidersHorizontal,Network,History,Trash2} from 'lucide-vue-next'
import Wave from './Wave.vue'

interface Snapshot {
  direct:DirectStatus
  ddns:DdnsStatus
  external:boolean;routeLabel:string
  error:string|null; accounts:string[]; active:number|null; signedIn:boolean
  plan:boolean; waiting:boolean; verified:boolean; welcome:boolean
  models:{id:string;name:string;images:boolean}[]
  model:string; latency:number|null; count:number
  phone:{port:number;running:boolean;address:string;moduleUrl:string;paired:boolean;until:number;code:string|null
    sessions:number;turns:number;photosUntil:number;clientVersion:string|null;photoPolicy:string;memory:boolean;canRetain:boolean
    events:{at:number;kind:string;ok:boolean;turn:number;ms:number}[]
    image:string|null;checkOnly:boolean;approvalMs:number|null;modelMs:number|null
    lastCheck:number|null;lastSeen:number|null;lastSuccess:number|null;ready:boolean}
}
const nav=[{title:'概览',icon:LayoutGrid},{title:'模型连接',icon:MessageCircle},{title:'iPhone 接入',icon:Smartphone},{title:'服务策略',icon:SlidersHorizontal},{title:'模型网关',icon:Network},{title:'会话与活动',icon:History},{title:'隐私与安全',icon:ShieldCheck}]
const page=ref(0), s=ref<Snapshot>(), error=ref(''), busy=ref(''), reply=ref(''), qr=ref(''), address=ref(''), time=ref(0), copied=ref(''), selected=ref(-1)
const modal=ref(''), native=isTauri(), networkQr=ref('')
const phone=computed(()=>s.value?.phone)
const paired=computed(()=>phone.value?.paired)
const policies:Record<string,string>={auto:'图片自动处理',confirm:'新照片需确认',once:'原图只发一次',block:'仅文字'}
const kinds:Record<string,string>={ask:'Siri 问答',vision:'视觉智能',compose:'写作工具',draw:'生成图片',edit:'编辑图片'}
const connected=computed(()=>s.value?.external||s.value?.plan)
const remaining=computed(()=>Math.max(0,(phone.value?.until||0)-time.value))
const waiting=computed(()=>busy.value==='connect'||s.value?.waiting)
const progress=computed(()=>[connected.value,s.value?.verified,paired.value].filter(Boolean).length)
const steps=computed(()=>[
  {title:s.value?.external?'连接网关':'连接 ChatGPT',icon:Fingerprint,sub:s.value?.external?s.value.routeLabel:s.value?.plan?'订阅已授权':s.value?.signedIn?'已登录，尚未授权使用额度':'通过官方授权使用订阅额度',done:connected.value},
  {title:'验证模型',icon:Activity,sub:s.value?.verified?(s.value.external?s.value.routeLabel:s.value.model)+(s.value.latency?' · '+s.value.latency+' ms':' · 已验证'):'发送一条简短的测试请求',done:s.value?.verified},
  {title:'配对 iPhone',icon:Smartphone,sub:paired.value?'已绑定设备':'通过 Shadowrocket 接入 Siri',done:paired.value},
])
const deviceLink=computed(()=>phone.value?.moduleUrl||phone.value?.address+'/SiriBridge.sgmodule')
const chooseDirect=ref(false)
const direct=computed(()=>!!s.value?.direct?.enabled)
const endpointOk=computed(()=>direct.value?s.value?.direct.listening:phone.value?.running)
const addressCmd=computed(()=>'tailscale serve --bg '+(phone.value?.port||17841))
const activeModel=computed(()=>s.value?.models.find(m=>m.id===s.value?.model))
const heroTitle=computed(()=>waiting.value?'等待浏览器授权':!connected.value?'连接你的 ChatGPT':!s.value?.verified?'验证模型连接':!paired.value?'连接你的 iPhone':'SiriBridge 已就绪')
const heroCopy=computed(()=>phone.value?.checkOnly?'仅测连接已开启，手机提问不会使用模型。请在「iPhone 接入」关闭。':waiting.value?'请在系统浏览器中完成登录和授权。':!connected.value?'让 Siri 使用你的 ChatGPT 订阅完成问答和写作。':!s.value?.verified?'选择模型，确认能完成一次真实请求。':!paired.value?'通过 HTTPS 将 Siri 请求交给这台 Mac。':'请对 Siri 说「问千问，今天适合读什么书？」')
function go(i:number) { networkQr.value=''; page.value=i; error.value=''; modal.value=''; window.scrollTo(0,0) }
function clock(t:number|null|undefined) {return t?new Date(t*1000).toLocaleTimeString('zh-CN',{hour12:false}):'暂无'}
let ticker:number|undefined, loading=false
async function sync() {
  time.value=Math.floor(Date.now()/1000)
  if(!native||loading)return
  loading=true
  try{
    const next=await invoke<Snapshot>('status')
    if(!s.value||s.value.direct?.enabled!==next.direct?.enabled)chooseDirect.value=!!next.direct?.enabled || !next.phone.address
    if(!s.value||s.value.phone.address!==next.phone.address){address.value=next.phone.address;networkQr.value=''}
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
  if(!connected.value)void login()
  else go(s.value?.verified?2:1)
}
async function cancel(){await invoke('cancel_login');await sync()}
async function test(){reply.value='';reply.value=await action<string>('test_plan')||''}
async function checkNetwork(){
  if(direct.value){await action('check_address');return}
  if(!address.value.trim()){error.value='先填写 Tailscale Serve 地址。';return}
  await action('configure',{address:address.value})
  if(!error.value)await action('check_address')
}
async function copy(v:string){
  try {await navigator.clipboard.writeText(v);copied.value=v;window.setTimeout(()=>{copied.value=''},1800)}
  catch{error.value='请选中文字并按 ⌘C 复制。'}
}
async function decision(kind:string,yes:boolean,conversation=false){
  const id=kind==='image'?phone.value?.image:phone.value?.code
  await action('decide',{kind,id:id||'',yes,conversation})
}
async function toggleNetwork(){
  networkQr.value=networkQr.value?'':await action<string>('network_qr')||''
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
      <div class="machine"><Monitor :size="19"/><div>此 Mac<small>SiriBridge 0.5.1</small></div></div>
    </div>
  </aside>
  <main :key="page">
    <header data-tauri-drag-region><h1>{{nav[page].title}}</h1><span class="status" :class="{online:endpointOk}"><i/>{{!native?'浏览器预览':endpointOk?(direct?'HTTPS 直连运行中':'本机服务运行中'):s?'本机服务未启动':'正在启动'}}</span></header>
    <div class="content">
      <div v-if="s?.error||error||(!direct&&phone?.running===false)" class="notice" role="alert">
        <CircleX :size="17"/><span>{{s?.error||error||'本机端口被占用。请关闭重复启动的 SiriBridge 后重试。'}}</span><button v-if="error" @click="error=''"><X :size="14"/></button>
      </div>
      <template v-if="page===0">
        <section class="hero">
          <Wave/>
          <div class="eyebrow"><span class="spark">✦</span> {{s?.external?s.routeLabel:s?.plan?'使用 ChatGPT 订阅':'SiriBridge · 连接助手'}}</div>
          <h2>{{heroTitle}}</h2><p>{{heroCopy}}</p>
          <button v-if="waiting" class="dark" @click="cancel"><LoaderCircle class="spin"/>取消登录</button>
          <button v-else class="dark" :disabled="!!busy" @click="hero">{{!connected?'Continue with ChatGPT':s?.verified?'iPhone 接入':'选择模型并验证'}}<ChevronRight/></button>
        </section>
        <div class="sectionHead"><h3>接入进度</h3><span>{{progress}} / 3 已完成</span></div>
        <section class="box rows">
          <button v-for="(step,i) in steps" :key="i" @click="go(i===2?2:1)">
            <span class="tile" :class="'t'+i"><component :is="step.icon" :size="20"/></span>
            <span class="rowName">{{step.title}}<small>{{step.sub}}</small></span>
            <span class="rowState" :class="{ok:step.done}"><CircleCheck v-if="step.done" :size="15"/>{{step.done?'已完成':i===0?'待授权':i===1?'待验证':'待配对'}}</span><ChevronRight :size="16"/>
          </button>
        </section>
        <footer><LockKeyhole :size="14"/>凭证保存在钥匙串。对话仅在 Mac 内存中短时保留。</footer>
      </template>
      <template v-else-if="page===1">
        <section v-if="s?.external" class="box block"><div class="title"><span class="tile t0"><Network/></span><div><h3>{{s.routeLabel}}</h3><small>此网关单独计费，不使用 ChatGPT 订阅。</small></div><button class="plain end" @click="go(4)">切换服务</button></div></section>
        <section v-else class="box block">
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
          <div class="title"><span class="tile t1"><Activity/></span><div><h3>{{s?.external?'网关验证':'订阅验证'}}</h3><small>发送固定文字，请模型回复「SiriBridge OK」</small></div>
            <button class="plain end" v-if="!s?.external" :disabled="!s?.plan||!!busy" @click="action('refresh_models')"><RefreshCw :class="{spin:busy==='refresh_models'}"/>刷新模型</button>
          </div>
          <div class="line">
            <select v-if="!s?.external" aria-label="选择模型" :value="s?.model||''" :disabled="!s?.models.length||!!busy" @change="reply='';action('select_model',{model:($event.target as HTMLSelectElement).value})">
              <option v-if="!s?.models.length" value="">{{s?.plan?'请先刷新模型列表':'授权后可选择模型'}}</option>
              <option v-for="m in s?.models" :value="m.id" :key="m.id">{{m.name}} {{m.images?' · 支持图片':''}}</option>
            </select>
            <button class="primary" :disabled="!connected||!!busy" @click="test"><LoaderCircle v-if="busy==='test_plan'" class="spin"/><Play v-else/>{{busy==='test_plan'?'验证中':s?.external?'验证网关':'验证订阅'}}</button>
          </div>
          <div v-if="s?.verified" class="success"><CircleCheck/>{{reply||(s.latency?'已完成真实请求':'已恢复上次验证')}}{{s.latency?' · '+s.latency+' ms':''}} <button class="link end" @click="go(2)">连接 iPhone <ChevronRight/></button></div>
          <p v-else class="sub">{{s?.external?'将向选定网关发起一次真实请求，可能收费。':'验证会消耗少量订阅额度。达到用量限制时停止，不自动切换至付费 API。'}}</p>
        </section>
        <footer><ShieldCheck :size="15"/>登录凭证仅交给本机 Rust 服务，iPhone 使用独立设备令牌。</footer>
      </template>
      <template v-else-if="page===2">
        <section v-if="!s?.verified" class="gate"><CircleHelp/>请先验证模型连接，再使用手机问答。<button class="link end" @click="go(1)">去验证 <ChevronRight/></button></section>
        <div v-if="s?.direct" class="transport" role="group" aria-label="接入方式">
          <button @click="chooseDirect=true" :aria-pressed="chooseDirect" :class="{chosen:chooseDirect}">HTTPS 直连{{direct?' · 当前':''}}</button>
          <button @click="chooseDirect=false" :aria-pressed="!chooseDirect" :class="{chosen:!chooseDirect}">Tailscale{{!direct&&phone?.address?' · 当前':''}}</button>
        </div>
        <DirectPanel v-if="s?.direct&&chooseDirect" :status="s.direct" :ddns="s.ddns" @changed="sync"/>
        <p v-if="direct&&!chooseDirect" class="gate">正在使用 HTTPS 直连。关闭直连后会恢复之前的私网配置。</p>
        <template v-if="direct===chooseDirect">
        <section class="box block">
          <template v-if="!direct">
          <div class="title"><span class="tile t1"><Wifi/></span><div><h3>私有连接</h3><small>{{phone?.ready?'已通过私有地址连接到这台 Mac':'在 Mac 上启动 Tailscale Serve，iPhone 使用小火箭内置的 Tailscale'}}</small></div></div>
          <div class="cmd"><code>{{addressCmd}}</code><button class="link" @click="copy(addressCmd)"><Check v-if="copied===addressCmd"/><Copy v-else/>复制</button></div>
          <div class="line"><input v-model="address" placeholder="https://mini.example.ts.net" aria-label="Tailscale Serve 地址" spellcheck="false" :disabled="paired" @keyup.enter="checkNetwork">
          <button class="plain" :disabled="!!busy||!phone?.running" @click="checkNetwork"><LoaderCircle v-if="busy==='check_address'" class="spin"/>检查连接</button></div>
          <p class="sub">请将访问范围限制到自己的 iPhone，保持 Funnel 关闭。</p>
          </template>
          <template v-else>
            <div class="title"><span class="tile t2"><Wifi/></span><div><h3>连接检查</h3><small>{{phone?.ready?'已检测到 HTTPS 入口响应':'若家中不支持公网回环，可直接用手机扫码检查'}}</small></div></div>
            <div class="cmd"><code>{{address}}</code><button class="link end" :disabled="!!busy||!endpointOk" @click="checkNetwork">从 Mac 检查</button></div>
          </template>
          <button class="link probe-link" v-if="phone?.address&&address===phone.address" :disabled="!!busy||!phone?.running" @click="toggleNetwork"><Activity/>{{networkQr?'收起手机检查':'手机网络检查 · 连测 30 次'}}</button>
          <div v-if="networkQr" class="line qr">
            <img :src="networkQr" alt="手机网络检查二维码">
            <div><p>用 iPhone 相机扫码，在 Safari 点「开始检查」。每次最多等 4 秒，结果仅在手机显示，不消耗模型额度。</p>
            <button class="link" @click="copy(address+'/health/check')"><Copy/>{{copied===address+'/health/check'?'已复制':'复制检查地址'}}</button></div>
          </div>
        </section>
        <section class="box block">
          <div class="title"><span class="tile t2"><Smartphone/></span><div><h3>Shadowrocket</h3><small>{{paired?'已配对一部 iPhone':phone?.code?'对照 Siri 提示的六位数，确认是自己的设备':'仅解密千问问答域名。已配对手机默认可直接识图。'}}</small></div>
          <button v-if="paired" class="plain end" @click="modal='unpair'"><Unplug/>撤销配对</button>
          <button v-else-if="remaining" class="plain end" @click="decision('pair',false)">取消 · {{remaining}}s</button>
          <button v-else class="primary end" :disabled="!s?.verified||!phone?.ready||address!==phone.address||!!busy" @click="startPair">开始配对</button>
          </div>
          <div v-if="phone?.code" class="line"><strong class="digits">{{phone.code}}</strong><button class="primary end" @click="decision('pair',true)">确认配对</button></div>
          <div v-else-if="remaining&&qr" class="line qr">
            <img :src="qr" alt="模块地址二维码">
            <div><p>将模块地址导入「配置 → 模块」，启用后说「嘿 Siri，问千问，测试配对」。首次问题不会发给模型。</p>
            <code>{{deviceLink}}</code><button class="link" @click="copy(deviceLink)"><Copy/>{{copied===deviceLink?'已复制':'复制模块地址'}}</button></div>
          </div>
          <div v-else-if="paired">
          <p v-if="phone?.checkOnly" class="gate"><ShieldCheck/>仅测连接已开启。用 Siri 向千问提问，Mac 不会调用模型。测试后请关闭。</p>
          <p v-else>{{policies[phone?.photoPolicy||'']}} · {{phone?.memory?'支持连续追问':'单轮会话'}} · 手机模块 {{phone?.clientVersion||'等待请求'}}</p>
          <small v-if="phone?.clientVersion && phone.clientVersion!=='0.3.0'">{{direct?'请停用私网模块，导入直连模块并使用当前配置。':'旧版私网模块仍可使用。切换公网时请导入新的直连模块。'}}</small>
          <p class="sub">设备校验 {{clock(phone?.lastCheck)}} ・ 最近请求 {{clock(phone?.lastSeen)}} ・ 最近成功 {{clock(phone?.lastSuccess)}}</p>
          <small v-if="phone&&!phone.checkOnly&&(phone.approvalMs!=null||phone.modelMs!=null)">
            <span v-if="phone.approvalMs!=null">等待图片确认 {{(phone.approvalMs/1000).toFixed(1)}} 秒　</span>
            <span v-if="phone.modelMs!=null">模型请求 {{(phone.modelMs/1000).toFixed(1)}} 秒</span>
          </small>
          <div class="line"><button :class="phone?.checkOnly?'primary':'plain'" :disabled="!!busy" :aria-pressed="!!phone?.checkOnly" @click="action('check_only',{enabled:!phone?.checkOnly})"><Activity/>{{phone?.checkOnly?'关闭仅测连接':'仅测连接'}}</button>
          <button class="link end" @click="copy(deviceLink)"><Copy/>{{copied===deviceLink?'已复制':'复制模块地址'}}</button></div></div>
          <p v-else class="sub">检查连接或打开手机检查页后可开始配对。仅从本机导入模块，5 分钟内核对六位码。请勿分享安装链接。</p>
        </section>
        </template>
      </template>
      <ServerSettings v-else-if="page===3||page===4" :gateway="page===4" @changed="reply='';sync()" @verify="go(1)"/>
      <template v-else-if="page===5">
        <section class="box block">
          <div class="title"><span class="tile t0"><History/></span><div><h3>当前会话</h3><small>只在内存中处理。清除会同时移除临时图片、活动记录和追问内容。</small></div>
          <button class="plain end" :disabled="!!busy" @click="action('clear_sessions')"><Trash2/>立即清除</button></div>
          <div class="meters">
            <div>活跃会话<strong>{{phone?.sessions||0}} 段</strong></div>
            <div>保留问答<strong>{{phone?.turns||0}} 轮</strong></div>
            <div>原图最长剩余<strong>{{!phone?.photosUntil?'无原图':phone.photosUntil===1?'随会话':Math.max(phone.photosUntil-time,0)+' 秒'}}</strong></div>
          </div>
        </section>
        <section class="box block">
          <div class="title"><span class="tile t2"><Activity/></span><div><h3>手机活动</h3><small>仅显示最近 12 次模型请求的类型、轮次和耗时。</small></div></div>
          <p class="sub" v-if="!phone?.events.length">还没有活动。手机完成一次提问后会在这里显示。</p>
          <div v-for="(event,i) in phone?.events" :key="i" class="event"><span>{{clock(event.at)}}</span><b>{{kinds[event.kind]}}</b><span>第 {{event.turn}} 轮</span><span>{{(event.ms/1000).toFixed(1)}} 秒</span><span :class="{ok:event.ok}">{{event.ok?'成功':'未完成'}}</span></div>
        </section>
      </template>
      <template v-else>
        <section class="box block">
          <div class="title"><span class="tile t1"><ShieldCheck/></span><h3>数据与权限</h3></div>
          <h4>本机存储</h4><p>授权凭证和配对信息保存在 macOS 钥匙串。手机只保存可撤销的设备令牌。关闭窗口后服务仍在运行，退出应用后停止。</p>
          <h4>发送范围</h4><p>会话中的前文与授权图片会重复发送给选定模型，可能增加用量。默认自动允许已配对手机提交图片，可在服务策略改为逐次确认或关闭。Mac 仅在内存暂存，服务商按其政策处理数据。</p>
          <h4>公网直连</h4><p>启用直连后，Mac 向 Let’s Encrypt 申请并自动续期证书。DDNS 使用物理网卡访问 ipify、AWS 和阿里云，密钥保存在本机钥匙串。ChatGPT 沿用系统代理和分流。关闭直连不影响 DDNS。</p>
          <h4>手机端解密</h4><p>模块只匹配 prod-yabuli.qianwen.com 的问答路径，无法阻止脚本未运行、模块失效或未匹配时系统直接访问千问。</p>
          <h4>订阅和计费</h4><p>仅供账户本人使用，不提供通用 API。可在 ChatGPT 用量设置中限制应用使用比例，并关闭额外点数消耗。</p>
          <div class="line"><button class="plain" @click="action('usage')">打开用量设置 <ArrowUpRight/></button><span class="sub">本次启动已完成 {{s?.count??0}} 次请求</span></div>
        </section>
      </template>
    </div>
  </main>
  <div v-if="phone?.image||s?.welcome||modal" class="overlay">
    <section role="dialog" aria-modal="true" class="box block dialog">
      <template v-if="phone?.image"><h3>允许发送这张图片？</h3><p>已配对的 iPhone 正在请求识图。确认后会把原图交给选定的模型。「仅这一次」不会保留原图。「允许本次对话」可在设定时间内复用原图。</p><div class="line"><button class="plain" @click="decision('image',false)">拒绝</button><button class="primary" @click="decision('image',true)">仅这一次</button><button class="primary" v-if="phone?.canRetain" @click="decision('image',true,true)">允许本次对话</button></div></template>
      <template v-else-if="s?.welcome"><h3>已授权使用 ChatGPT 订阅</h3><p>符合条件的请求会消耗你现有的订阅额度，具体限额与额外点数开关可在 ChatGPT 设置中管理。</p><div class="line"><button class="plain" @click="action('usage')">管理用量</button><button class="primary" :disabled="!!busy" @click="action('welcome_seen')">知道了</button></div></template>
      <template v-else><h3>{{modal==='disconnect'?'退出 ChatGPT？':'撤销设备配对？'}}</h3><p>{{modal==='disconnect'?'清除本机登录凭证并撤销手机配对。保留账号标识用于下次登录。':'直连和私网的设备令牌都会失效，重新使用需要再次配对。'}}</p>
        <div class="line"><button class="plain" @click="modal=''">取消</button><button class="danger" @click="confirm">确认</button></div></template>
    </section>
  </div>
</div>
</template>
<style scoped>
.transport{display:flex;gap:4px;padding:4px;border-radius:12px;background:#f0eff6;margin-bottom:18px}
.transport button{flex:1;justify-content:center;font-size:14px;font-weight:500;color:#66657a;height:35px;border-radius:9px}
.transport .chosen{color:#5238bf;background:white;box-shadow:0 1px 4px #1f145315}
.probe-link{margin-top:13px}.qr code{overflow-wrap:anywhere;word-break:break-all}
</style>
