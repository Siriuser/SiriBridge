<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { ChevronDown, LoaderCircle, RefreshCw, Repeat2 } from 'lucide-vue-next'

export type DdnsStatus = {
  enabled: boolean; service: string; target: string; ip: string | null
  interface: string | null; checkedAt: number; updatedAt: number; issue: string | null; busy: boolean
}
type Probe = { interface: string; publicIp: string }
type Preview = Probe & {
  service: string; target: string; currentIp: string; recordId: string
}
const props = defineProps<{ status: DdnsStatus; address: string; locked: boolean }>()
const emit = defineEmits<{ changed: []; busy: [value: boolean]; invalidate: [] }>()
const expanded = ref(false)
const actions = ref<HTMLElement>()
const keyId = ref(''), secret = ref(''), error = ref(''), pending = ref('')
const preview = ref<Preview>()
const probe = ref<Probe>()
const saved = computed(() => !!props.status.service)
const disabled = computed(() => props.locked || props.status.busy || !!pending.value)
const changed = computed(() => preview.value?.currentIp !== preview.value?.publicIp)
const needsKeys = computed(() => !saved.value || !!keyId.value || !!secret.value)
const ready = computed(() => !!props.address && (!needsKeys.value || (!!keyId.value && !!secret.value)))
function reset() {
  preview.value = undefined
  error.value = ''
}
function clearFields() {
  probe.value = undefined
  keyId.value = secret.value = ''
  reset()
}
watch([() => props.address, keyId, secret], reset, { flush: 'sync' })
watch(() => props.status.enabled, clearFields)
watch(() => props.status.checkedAt, () => { if (props.status.enabled) error.value = '' })
function stamp(t: number) {
  return new Date(t * 1000).toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false })
}
async function run(op: 'probe' | 'preview' | 'enable' | 'pause' | 'forget' | 'sync') {
  if (disabled.value) return
  if ((op === 'preview' || op === 'enable') && !ready.value) return
  if (op === 'enable' && !preview.value) return
  pending.value = op
  emit('busy', true)
  error.value = ''
  try {
    probe.value = undefined
    if (op === 'probe') {
      preview.value = undefined
      probe.value = await invoke<Probe>('ddns_probe')
      return
    }
    if (op === 'preview' || op === 'enable') {
      const args = {address: props.address, keys: needsKeys.value ? {keyId: keyId.value, secret: secret.value} : null}
      if (op === 'preview') {
        preview.value = undefined
        preview.value = await invoke<Preview>('ddns_preview', args)
        await nextTick()
        actions.value?.scrollIntoView({block: 'nearest'})
        return
      }
      await invoke('ddns_enable', {...args, expected: preview.value})
      emit('invalidate')
    } else if (op === 'sync') {
      await invoke('ddns_sync')
      emit('invalidate')
    } else {
      await invoke('ddns_stop', {forget: op === 'forget'})
      expanded.value = false
    }
    clearFields()
  } catch (e) {
    preview.value = undefined
    error.value = String(e)
  } finally {
    pending.value = ''
    emit('busy', false)
    emit('changed')
  }
}
</script>

<template>
  <section class="ddns" aria-label="阿里云 DDNS">
    <div class="row">
      <Repeat2 class="symbol"/>
      <div class="info">
        <b>阿里云 DDNS</b>
        <small v-if="status.enabled || saved">
          {{status.enabled ? '已启用' : '已暂停'}} · {{status.target}}<span v-if="status.ip"> · {{status.ip}}</span>
        </small>
        <small v-else>可选 · 通过物理网卡自动更新家庭公网 IPv4</small>
      </div>
      <LoaderCircle v-if="disabled && !locked" class="spin"/>
      <button v-if="status.enabled" class="link" :disabled="disabled" @click="run('pause')">暂停 DDNS</button>
      <button v-else class="link" aria-controls="ddns-form" :aria-expanded="expanded" :disabled="disabled"
        @click="clearFields(); expanded = !expanded">{{expanded ? '收起' : '配置 DDNS'}}<ChevronDown :class="{flip:expanded}"/></button>
    </div>
    <div v-if="error || status.issue" class="notice" role="alert">{{error || status.issue}}</div>
    <div v-if="status.enabled" class="row running">
      <div class="info">
        <small><span v-if="status.interface">{{status.interface}} 直连 · </span>每 5 分钟检查 · {{status.checkedAt ? '最近成功 ' + stamp(status.checkedAt) : '等待首次成功'}}
          <span v-if="status.updatedAt"> · 最近更新 {{stamp(status.updatedAt)}}</span></small>
        <small v-if="status.service !== status.target">保留 {{status.service}} 的别名，仅更新目标 A 记录。</small>
      </div>
      <button class="link" :disabled="disabled" @click="run('sync')"><RefreshCw/>立即同步</button>
    </div>
    <form v-else-if="expanded" id="ddns-form" autocomplete="off" @submit.prevent="run('preview')">
      <div class="row egress">
        <div class="info">
          <b>物理网卡直连</b>
          <small>自动选择以太网或 Wi-Fi，用 ipify 和 AWS 核对出口。ChatGPT 沿用原代理。</small>
          <small v-if="probe" class="verified" role="status"><code>{{probe.interface}}</code> · 两处结果一致 · <code>{{probe.publicIp}}</code></small>
        </div>
        <button type="button" class="plain" :disabled="disabled" @click="run('probe')">{{pending==='probe' ? '检测中…' : '检测出口'}}</button>
      </div>
      <small>沿用上方域名，自动识别同域别名。{{saved ? '留空沿用已保存的密钥，换密钥请填写两项。' : '启用后将密钥存入本机钥匙串。'}}</small>
      <div class="keys">
        <label>AccessKey ID<input v-model.trim="keyId" type="password" autocomplete="off" :disabled="disabled" spellcheck="false" :placeholder="saved ? '已保存' : '阿里云 AccessKey ID'"></label>
        <label>AccessKey Secret<input v-model.trim="secret" type="password" autocomplete="new-password" :disabled="disabled" spellcheck="false" :placeholder="saved ? '已保存' : '阿里云 AccessKey Secret'"></label>
      </div>
      <small>预检会核对出口并读取阿里云记录。启用后每 5 分钟检查，仅在地址变化时更新。请先核对家中 WAN 地址。</small>
      <div v-if="preview" class="plan" aria-live="polite">
        <div><code>{{preview.interface}}</code> 直连 · 将维护 <code>{{preview.target}}</code> 的 A 记录<span v-if="preview.service !== preview.target">，保留入口别名</span></div>
        <div v-if="changed">当前 <code>{{preview.currentIp}}</code> → 将改为 <code>{{preview.publicIp}}</code></div>
        <div v-else>已匹配 <code>{{preview.publicIp}}</code>，本次无需改动</div>
      </div>
      <div ref="actions" class="actions">
        <button v-if="saved" class="link forget" type="button" :disabled="disabled" @click="run('forget')">清除本机 DDNS 配置</button>
        <button class="plain" type="submit" :disabled="!ready || disabled">{{preview ? '重新检查' : '只读预检'}}</button>
        <button v-if="preview" class="primary" type="button" :disabled="disabled" @click="run('enable')">{{changed ? '更新并启用 DDNS' : '启用 DDNS'}}</button>
      </div>
    </form>
  </section>
</template>

<style scoped>
.ddns{margin-top:19px;padding:16px 0 0;border-top:1px solid var(--line)}
.row,.actions{display:flex;gap:12px;align-items:center}
.row .info{flex:1;min-width:0;overflow-wrap:anywhere;user-select:text;-webkit-user-select:text}
.row b{font-size:13px;font-weight:580}
.symbol{width:20px;height:20px;color:var(--accent)}
.flip{transform:rotate(180deg)}
.running,form{margin-top:12px}
.egress{background:#f6f6fb;padding:12px 14px;border-radius:11px;margin-bottom:14px}
.egress b{font-weight:570;font-size:13px}
.egress small{margin-top:3px}
.egress .verified{color:#147258;font-weight:520}
.egress button{background:white}
.keys{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px;margin:14px 0 10px}
label{display:grid;gap:6px;font-size:12px;font-weight:550;color:#4c4d60}
input{min-width:0;padding:0 12px;height:36px;border:1px solid #dcdce6;border-radius:9px;background:#fcfcfe;font-size:13px;font-weight:400}
.actions{scroll-margin-bottom:24px;justify-content:flex-end;margin-top:12px;flex-wrap:wrap}
.forget{margin-right:auto;color:#a44640}
.notice{margin:12px 0 0}
.plan{background:#f4f3fe;color:#524a83;line-height:1.8;border-radius:10px;padding:12px 14px;font-size:13px;margin-top:12px}
</style>
