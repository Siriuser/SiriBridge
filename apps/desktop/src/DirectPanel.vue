<script setup lang="ts">
import {onMounted,ref} from 'vue'
import {invoke} from '@tauri-apps/api/core'
import {Globe2,LoaderCircle,Check,ArrowUpRight} from 'lucide-vue-next'
export type DirectStatus = {
  enabled:boolean; listening:boolean; busy:boolean; issue:string|null
  address:string; localPort:number; expires:number; renewAt:number
}
type Preview={address:string;ips:string[]}
const props=defineProps<{status:DirectStatus}>()
const emit=defineEmits<{changed:[]}>()
const address=ref(props.status.address)
const preview=ref<Preview>(), error=ref(''), busy=ref(false), lan=ref<string[]>([])
onMounted(async()=>{try{lan.value=await invoke<string[]>('lan_targets')}catch{lan.value=[]}})
function day(t:number){return t?new Date(t*1000).toLocaleDateString('zh-CN'):'—'}
async function run(mode:'check'|'start'|'stop'){
  if(busy.value||props.status.busy)return
  error.value='';busy.value=true
  try{
    if(mode==='check'){
      preview.value=await invoke<Preview>('direct_preview',{address:address.value})
      address.value=preview.value.address
    }else if(mode==='start'&&preview.value){
      await invoke('direct_enable',{address:preview.value.address,agree:true})
      preview.value=undefined
    }else if(mode==='stop'){
      await invoke('direct_disable')
    }
  }catch(e){error.value=String(e)}
  finally{busy.value=false;emit('changed')}
}
</script>

<template>
  <section class="box block">
    <div class="title">
      <span class="tile t1"><Globe2/></span>
      <div><h3>HTTPS 直连</h3><small>使用现有 DDNS 域名，Mac 自动管理 HTTPS 证书</small></div>
      <button v-if="status.enabled" class="link end" :disabled="busy||status.busy" @click="run('stop')">关闭直连</button>
    </div>
    <div v-if="error||status.issue" class="notice" role="alert">{{error||status.issue}}</div>
    <div v-if="status.busy" class="cmd" role="status"><LoaderCircle class="spin"/>正在验证域名和申请证书，请保持应用运行。</div>
    <template v-if="status.enabled">
      <div class="success" v-if="status.listening"><Check/>正在监听 TCP {{status.localPort}} · 证书有效至 {{day(status.expires)}} · 计划续期 {{day(status.renewAt)}}</div>
      <p class="sub" v-else>HTTPS 服务尚未就绪，请检查端口转发与域名解析。</p>
    </template>
    <form v-else @submit.prevent="run('check')">
      <label for="public-address">你的域名</label>
      <div class="line entry">
        <input id="public-address" placeholder="siri.example.com" v-model.trim="address" required spellcheck="false" :disabled="busy||status.busy" @input="preview=undefined;error=''">
        <button :class="preview?'plain':'primary'" type="submit" :disabled="!address||busy||status.busy"><LoaderCircle v-if="busy&&!status.busy" class="spin"/>检查解析</button>
      </div>
      <p v-if="!preview" class="sub">仅使用本机 DNS 查询 A 记录。无需云密钥，不修改解析或打开端口。</p>
      <template v-else>
        <div class="success"><Check/>已解析到 <code>{{preview.ips.join(' · ')}}</code></div>
        <p class="sub">请核对与家中公网地址一致。证书签发后域名将公开。点击启用即表示同意
          <button type="button" class="link" @click="invoke('subscriber_agreement')">Let’s Encrypt 订户协议 <ArrowUpRight/></button>。</p>
      </template>
    </form>
    <div class="forward">
      <b>公网 TCP 443</b><span>→</span><b>Mac TCP {{status.localPort}}</b>
      <code class="end" v-if="lan.length">{{lan.join(' · ')}}</code>
    </div>
    <p class="sub">首次签发及续期需要公网 443 转到这台 Mac。请让原有 DDNS 更新器持续运行。</p>
    <div class="line" v-if="preview&&!status.enabled"><button class="primary end" :disabled="busy||status.busy" @click="run('start')">启用 HTTPS 直连</button></div>
  </section>
</template>
<style scoped>
.entry{margin-top:8px!important}
label{font-size:13px;font-weight:550}
.notice,.cmd{margin-bottom:14px}
.entry+.success{margin-top:14px}
.forward{display:flex;align-items:center;gap:12px;background:#f7f7fc;border:1px solid #eeeef7;padding:14px;border-radius:11px;font-size:13px;margin-top:20px;flex-wrap:wrap}
.forward span{color:var(--accent)}
.forward b{font-weight:550}
code{user-select:text;overflow-wrap:anywhere}
.sub button{font-size:12px;display:inline-flex}
.sub{line-height:1.65}
</style>
