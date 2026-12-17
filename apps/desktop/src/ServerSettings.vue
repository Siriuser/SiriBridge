<script setup lang="ts">
import { ref,computed,onMounted } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { Settings2, Image, History, Trash2, Plus, Globe2, ChevronDown, Network, CircleCheck, SlidersHorizontal } from 'lucide-vue-next'

type Settings={ memory:boolean; textMinutes:number;imageMinutes:number;photoPolicy:string;search:boolean;chat:boolean;compose:boolean;vision:boolean;clock:boolean;timeout:number;maxTokens:number;chatPrompt:string;visionPrompt:string;composePrompt:string;route:string;draw:string }
type Endpoint={ id:string;name:string;format:string;base:string;model:string;images:boolean;drawing:string }
type Panel={settings:Settings;profiles:Endpoint[]}
const props=defineProps<{gateway:boolean}>()
const emit=defineEmits<{changed:[];verify:[]}>()
const templates=[
  ['OpenAI','responses','https://api.openai.com/v1'],
  ['Claude','anthropic','https://api.anthropic.com/v1'],
  ['Gemini','gemini','https://generativelanguage.googleapis.com/v1beta'],
  ['DeepSeek','deepseek','https://api.deepseek.com'],
  ['Grok','grok','https://api.x.ai/v1'],
  ['Azure OpenAI','azure',''],
  ['自定义网关','chat','']
]
const formats:Record<string,string>={chat:'Chat Completions',responses:'Responses',anthropic:'Claude Messages',gemini:'Gemini 原生',deepseek:'DeepSeek',grok:'Grok',azure:'Azure OpenAI v1'}
const rules=[['auto','自动允许','已配对手机直接识图，保留原图供追问'],['confirm','在 Mac 确认','每张新图可选仅一次或本次对话'],['once','自动允许一次','不留原图，只能依据文字追问'],['block','只允许文字','拒绝包含照片的请求']]
const features=[['chat','Siri 问答'],['compose','写作工具'],['vision','视觉智能']] as const
const prompts=[['chatPrompt','日常问答'],['visionPrompt','识图与追问'],['composePrompt','撰写与修改']] as const
const preferences=ref<Settings>()
const profiles=ref<Endpoint[]>([])
const drawing=computed(()=>profiles.value.filter(p=>p.drawing&&!['anthropic','deepseek'].includes(p.format)))
const current=ref<Endpoint>()
const key=ref(''),busy=ref(false),error=ref(''),info=ref(''),models=ref<string[]>([]),pendingDelete=ref(false)
const saved=ref(''),route=ref('')
const changed=computed(()=>JSON.stringify(preferences.value)!==saved.value)
async function perform(work:()=>Promise<void>){
  if(busy.value)return
  error.value='';info.value='';busy.value=true
  try{await work()}catch(e){error.value=String(e)}finally{busy.value=false}
}
async function load(){
  const value=await invoke<Panel>('settings')
  profiles.value=value.profiles
  preferences.value=value.settings
  route.value=value.settings.route
  saved.value=JSON.stringify(value.settings)
}
function save(){
  void perform(async()=>{
    const next=preferences.value!
    const switched=next.route!==route.value
    await invoke('save_settings',{settings:next})
    await load();emit('changed')
    info.value=switched?'已切换，请验证新连接。':'已保存到此 Mac。新规则已生效。'
  })
}
function edit(p?:Endpoint){
  current.value=p?{...p}:{id:'',name:'',base:'',format:'chat',model:'',images:false,drawing:''}
  models.value=[];key.value='';pendingDelete.value=false;error.value='';info.value=''
}
function useTemplate(values:string[]){
  if(!current.value)return
  Object.assign(current.value,{name:values[0],format:values[1],base:values[2],model:'',drawing:'',images:false})
  key.value='';models.value=[]
}
function persist(){
  void perform(async()=>{
    const id=await invoke<string>('put_profile',{endpoint:current.value,key:key.value})
    key.value=''
    await load();edit(profiles.value.find(p=>p.id===id));emit('changed')
    info.value='网关已保存。选择用途并保存路由后才会接收请求。'
  })
}
function remove(){
  if(!pendingDelete.value){pendingDelete.value=true;return}
  void perform(async()=>{
    await invoke('delete_profile',{id:current.value?.id})
    current.value=undefined;key.value='';await load();emit('changed');info.value='网关和对应密钥已移除。'
  })
}
async function listModels(){
  await perform(async()=>{models.value=await invoke<string[]>('profile_models',{id:current.value!.id});info.value='已取得 '+models.value.length+' 个模型，请从列表选择。'})
}
onMounted(()=>perform(load))
</script>

<template>
  <div v-if="error" class="notice" role="alert">{{error}}</div>
  <div v-if="info" class="success" role="status"><CircleCheck/>{{info}}</div>
  <form v-if="preferences&&!current" @submit.prevent="save">
    <div class="toolbar"><span>{{changed?'有未保存的更改，保存将清空当前对话':'设置由 Mac 执行，重启后保留'}}</span>
      <button class="primary" :disabled="busy||!changed">保存{{gateway?'路由':'策略'}}</button>
    </div>
    <template v-if="!gateway">
      <section class="box block">
        <div class="title"><span class="tile t1"><Image/></span><div><h3>图片授权</h3><small>适用于已配对的 iPhone，选择后无需每次配置。</small></div></div>
        <div class="choices">
          <button type="button" v-for="rule in rules" :class="{chosen:preferences.photoPolicy===rule[0]}" :aria-pressed="preferences.photoPolicy===rule[0]" @click="preferences.photoPolicy=rule[0]"><strong>{{rule[1]}}</strong><small>{{rule[2]}}</small></button>
        </div>
        <p class="sub" v-if="preferences.photoPolicy==='auto'">手机提交的图片会发给选定模型。同一会话的追问可能再次发送原图，使用相应额度。</p>
      </section>
      <section class="box block">
        <div class="title"><span class="tile t2"><History/></span><div><h3>连续对话</h3><small>会话保存在本机内存，退出应用后清除。</small></div><input class="end" type="checkbox" role="switch" aria-label="连续对话" v-model="preferences.memory"></div>
        <div v-if="preferences.memory" class="grid">
          <label>文字闲置时间（分钟）<input type="number" min="0" max="525600" required v-model.number="preferences.textMinutes"></label>
          <label>原图保留时间（分钟）<input type="number" min="0" max="525600" required v-model.number="preferences.imageMinutes" :disabled="['once','block'].includes(preferences.photoPolicy)"></label>
        </div>
        <p v-if="preferences.memory" class="sub">0 表示不限时间。文字从最新一轮成功回答计时，图片从首次授权计时，最迟随对话清除。保留最近 6 段，每段最多 12 轮。原图到期后只能参考文字。</p>
        <p v-else class="sub">每次提问独立处理，回答完成后不保留图片或文字。</p>
      </section>
      <section class="box block">
        <div class="title"><span class="tile t0"><SlidersHorizontal/></span><h3>接入范围</h3></div>
        <label class="entry" v-for="item in features">{{item[1]}}<input type="checkbox" role="switch" v-model="preferences[item[0]]"></label>
        <p class="sub">关闭的功能由新版手机脚本交还千问处理，原始内容可能发送给千问。</p>
        <label class="entry">联网搜索与来源卡片<input type="checkbox" role="switch" v-model="preferences.search"></label>
        <small>向当前服务请求联网搜索，视账号与模型支持情况生效。不会自动换服务商。</small>
        <label class="entry">提供手机当前时间<input type="checkbox" role="switch" v-model="preferences.clock"></label>
      </section>
      <section class="box block">
        <div class="title"><span class="tile t1"><Settings2/></span><h3>回答方式</h3></div>
        <label class="prompt" v-for="row in prompts">{{row[1]}}<textarea v-model="preferences[row[0]]" rows="3" maxlength="2000" placeholder="留空使用内置提示词"></textarea></label>
        <div class="grid">
          <label>网关等待时间（秒）<input type="number" min="10" max="90" required v-model.number="preferences.timeout"></label>
          <label>外部网关输出上限（0 为默认）<input type="number" min="0" max="100000" required v-model.number="preferences.maxTokens"></label>
        </div>
      </section>
    </template>
    <template v-else>
      <section class="box block">
        <div class="title"><span class="tile t0"><Network/></span><div><h3>按用途选择服务</h3><small>外部网关使用独立密钥和计费。没有自动回退。</small></div></div>
        <div class="grid">
          <label>问答、写作与识图<select v-model="preferences.route"><option value="">ChatGPT 订阅</option><option v-for="p in profiles.filter(p=>p.model)" :value="p.id">{{p.name}} · {{p.model}}</option></select></label>
          <label>画图与改图<select v-model="preferences.draw"><option value="">关闭</option><option v-for="p in drawing" :value="p.id">{{p.name}} · {{p.drawing}}</option></select></label>
        </div>
        <p v-if="preferences.draw" class="notice">开启后，明确的「画一张」「改图」请求会使用绘图网关，可能单独收费。参考图会交给绘图网关。</p>
        <div class="line"><button type="button" class="plain" :disabled="changed" @click="emit('verify')">前往验证连接</button></div>
      </section>
      <section class="box block">
        <div class="title"><span class="tile t1"><Globe2/></span><h3>我的网关</h3><button type="button" :disabled="changed" class="plain end" @click="edit()"><Plus/>添加网关</button></div>
        <p class="sub" v-if="!profiles.length">已使用 ChatGPT 订阅时无需填写 API 密钥。如需生成图片，请另行添加支持绘图的网关。</p>
        <button v-for="p in profiles" :key="p.id" class="entry profile" :disabled="changed" type="button" @click="edit(p)">{{p.name}}<small>{{formats[p.format]}}</small><ChevronDown/></button>
      </section>
    </template>
  </form>
  <form v-if="current" class="box block" @submit.prevent="persist">
    <div class="title"><h3>{{current.id?'编辑网关':'添加网关'}}</h3><button type="button" class="plain end" @click="current=undefined;key='';error='';info=''">返回</button></div>
    <div class="choices templates" v-if="!current.id"><button type="button" v-for="t in templates" @click="useTemplate(t)">{{t[0]}}</button></div>
    <div class="grid">
      <label>名称<input v-model.trim="current.name" required placeholder="我的模型网关"></label>
      <label>接口格式<select v-model="current.format"><option v-for="(label,id) in formats" :value="id">{{label}}</option></select></label>
    </div>
    <label class="prompt">HTTPS 根地址（含 API 版本路径）<input v-model.trim="current.base" type="url" required placeholder="https://example.invalid/v1"></label>
    <label class="prompt">API 密钥<input type="password" autocomplete="off" v-model.trim="key" :placeholder="current.id?'留空保留现有密钥':'仅保存在此 Mac 的钥匙串'" :required="!current.id"></label>
    <div class="grid">
      <label>对话模型<input list="models" v-model.trim="current.model" placeholder="可稍后选择"></label>
      <label>绘图模型<input list="models" v-model.trim="current.drawing" placeholder="可选" :disabled="['anthropic','deepseek'].includes(current.format)"></label>
    </div>
    <datalist id="models"><option v-for="model in models" :value="model"/></datalist>
    <label class="entry">此对话模型支持图片<input type="checkbox" role="switch" v-model="current.images"></label>
    <div class="line" v-if="current.id">
      <button class="plain" type="button" :disabled="busy" @click="listModels">读取已保存网关的模型</button>
      <button class="plain" v-if="current.format==='deepseek'" type="button" @click="perform(async()=>{info=await invoke('balance',{id:current?.id})})">查询余额</button>
    </div>
    <div class="line"><button v-if="current.id" class="link remove" type="button" :disabled="busy" @click="remove">{{pendingDelete?'确认删除此网关':'删除网关'}}</button>
    <button class="primary end" :disabled="busy">保存网关</button></div>
  </form>
</template>

<style scoped>
.toolbar,.entry{display:flex;align-items:center;justify-content:space-between;gap:14px}
.toolbar{position:sticky;top:0;background:white;z-index:2;padding:10px 0 16px;color:#666775;font-size:13px}
.entry{padding:13px 0;border-top:1px solid #efeff5}
.grid,.choices{display:grid;grid-template-columns:1fr 1fr;gap:12px}
.choices button{display:block;text-align:left;white-space:normal;padding:14px;border:1px solid #e7e6ec;border-radius:12px;font-weight:500;font-size:14px}
.choices small{font-size:12px}.choices button:hover{background:#fafafa}.choices button.chosen{color:#5035ba;border-color:#9a83fa;background:#f6f4ff}
.grid,.prompt{margin-top:16px}.prompt,.grid label{display:grid;gap:8px;font-size:13px;color:#565665}
input:not([type=checkbox]),textarea,select{border:1px solid #dedfe5;border-radius:8px;padding:10px 12px;min-width:0;width:100%;color:#242432;background:#fafafd;font:inherit;resize:vertical}
input:focus,textarea:focus,select:focus{outline:2px solid #bbb1f1}
input[type=checkbox]{appearance:none;width:36px;height:22px;border-radius:14px;background:#c5c6cf;position:relative;cursor:pointer;flex:none}
input[type=checkbox]:checked{background:var(--accent)}
input[type=checkbox]:before{content:"";display:block;border-radius:50%;position:absolute;width:16px;height:16px;top:3px;left:3px;background:white}
input[type=checkbox]:checked:before{transform:translateX(14px)}
.templates{grid-template-columns:repeat(4,1fr);gap:6px}.templates button{padding:8px;text-align:center;font-size:12px}
.profile{width:100%;justify-content:flex-start}.profile svg{margin-left:auto;transform:rotate(-90deg)}
.remove{color:#ae3435}.success,.notice{margin-bottom:14px}
</style>
