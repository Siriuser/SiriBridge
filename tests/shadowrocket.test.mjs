import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { test } from "node:test"
import { runInNewContext } from "node:vm"

const gateway = "https://mini.example.ts.net"
const key = "SiriBridgeDevice_v1_mini.example.ts.net"
const device = "D".repeat(43)
const base = "https://prod-yabuli.qianwen.com/v1/sessions/"
const source = file => readFileSync(new URL("../modules/shadowrocket/" + file,import.meta.url),"utf8").replaceAll("__BRIDGE__",gateway).replaceAll("__BRIDGE_HOST__",new URL(gateway).hostname)
const handler = source("request.js")
const message = (content,role="user") => ({type:"message",message:{role,content}})
const image = url => ({type:"image_url",image_url:{url}})
const text = value => ({type:"text",text:value})
const picture = "data:image/png;base64,iVBORw0KGgo="

async function simulate({
  initial = device,
  input = [message([text("嘿 Siri，问千问 七乘八是多少？")])],
  agent = "Siri (iPhone)",
  path = "responses",
  extra = {},
  body = JSON.stringify({ input, ...extra }),
  replies = [[200,{paired:true}],[200,{answer:"56"}]],
  readThrows = false,
  storageWorks = true
}={}) {
  const storage = new Map([[key, initial]])
  const calls = []
  const completions = []
  const request = {
    url:base+path, body, method:"POST",
    headers:{"User-Agent":agent,Cookie:"private-cookie",Authorization:"private-auth","X-User":"private-id"}
  }
  await runInNewContext(handler,{
    $request:request,
    $persistentStore:{
      read:k=>{ if(readThrows) throw {reason:"private-detail"};return storage.get(k) },
      write:(value,k)=>{ if(storageWorks)storage.set(k,value);return storageWorks }
    },
    $httpClient:{post(opts,callback){
      const reply = replies[calls.length]
      calls.push(JSON.parse(JSON.stringify(opts)))
      if(!reply) return callback("network unavailable")
      if(typeof reply==="string")return callback(reply)
      if(reply.raw!==undefined)return callback(null,{status:reply.status},reply.raw)
      callback(null,{status:reply[0]},JSON.stringify(reply[1]))
    }},
    $done:envelope=>completions.push(envelope)
  },{timeout:1000})
  await new Promise(resolve=>setImmediate(resolve))
  assert.equal(completions.length,1)
  const {response} = completions[0]
  assert.equal(response.status,200)
  assert.equal(response.headers["Cache-Control"],"no-store")
  assert.match(response.headers["Content-Type"],/^text\/event-stream/)
  const frames = response.body.trim().split("\n\n").map(event=>{
    const [type,line] = event.split("\n")
    const data = JSON.parse(line.slice(6))
    assert.equal(type,"event: "+data.type)
    return {type:data.type, payload:data[data.type]}
  })
  const full = frames.find(item=>item.type.endsWith(".value.done")).payload.value
  const deltas = frames.filter(item=>item.type.endsWith(".value.delta")).map(item=>item.payload.delta)
  assert.equal(deltas.join(""),full)
  const last = frames.at(-1)
  assert.equal(last.type,"session.response.done")
  assert.equal(last.payload.choices[0].status,"completed")
  assert.equal(last.payload.choices[0].output[0].message.content[0].text.value,full)
  assert.doesNotMatch(JSON.stringify(calls),/private-cookie|private-auth|private-id/)
  assert.ok(calls.every(c=>c.url.startsWith(gateway+"/") && c.headers["X-SiriBridge"]==="1"))
  assert.ok(!response.body.includes(device))
  return {value:JSON.parse(full),calls,stored:storage.get(key),frames}
}

test("module restricts the hostname and only matches response endpoints",()=>{
  const config = source("SiriBridge.sgmodule.in")
  const rule = new RegExp(config.match(/pattern=([^,]+),/)[1])
  assert.equal(config.split("hostname = ")[1].trim(),"%APPEND% prod-yabuli.qianwen.com")
  assert.ok(config.includes("script-path="+gateway+"/client/v1/request.js?v=0.1.3,"))
  assert.deepEqual(config.split("\n").filter(l=>l.startsWith("DOMAIN")),["DOMAIN,mini.example.ts.net,TAILSCALE"])
  assert.ok(rule.test(base+"responses") && rule.test(base+"sess_123/responses?test=1"))
  for (const other of [base+"accounts",base+"responses/other","https://example.invalid/v1/sessions/responses"]) {
    assert.ok(!rule.test(other))
  }
})

test("first request only pairs and discards private content",async()=>{
  const {calls,stored,value}=await simulate({initial:"",replies:[[200,{device,code:"123456"}]]})
  assert.equal(calls.length,1)
  assert.equal(calls[0].url,gateway+"/device/pair")
  assert.equal(calls[0].headers.Authorization,undefined)
  assert.equal(calls[0].body,"{}")
  assert.equal(stored,device)
  assert.match(value.content,/123456/)
})

test("pending, failed storage and revoked states never upload questions",async()=>{
  const waiting=await simulate({replies:[[200,{code:"654321"}]]})
  assert.equal(waiting.calls.length,1)
  assert.match(waiting.value.content,/654321/)
  const failed=await simulate({initial:"",replies:[[200,{device,code:"123456"}]],storageWorks:false})
  assert.match(failed.value.content,/保存失败/)
  const revoked=await simulate({replies:[[401,{error:"未配对"}],[403,{error:"配对已关闭"}]]})
  assert.equal(revoked.stored,"")
  assert.equal(revoked.value.content,"配对已关闭")
  assert.ok(revoked.calls.every(c=>c.body==="{}"))
})

test("only the last question and the device's own authorization are forwarded",async()=>{
  const {calls,value}=await simulate({input:[
    message([image(picture),text("earlier")]),message("last reply","assistant"),
    message([text("嘿 Siri，问千问 七乘八是多少？")])
  ]})
  assert.deepEqual(calls.map(c=>c.url),[gateway+"/device/check",gateway+"/siri/ask"])
  assert.ok(calls.every(c=>c.headers.Authorization==="Bearer "+device))
  assert.deepEqual(JSON.parse(calls[1].body),{kind:"ask",text:"七乘八是多少？"})
  assert.equal(value.content,"56")
})

test("resumed sessions preserve ID and return valid Unicode SSE across chunks",async()=>{
  const answer = '第一行\n"第二行"\\'+"🌅".repeat(90)
  const {value,frames}=await simulate({path:"sess_existing/responses",replies:[[200,{paired:true}],[200,{answer}]]})
  assert.equal(frames[0].type,"session.response.created")
  assert.equal(frames.at(-1).payload.session_id,"sess_existing")
  assert.equal(value.content,answer)
})

test("writing and visual requests use the expected output field and attachment",async()=>{
  const writing=await simulate({agent:"WritingTools/1",input:[message("写一首诗")]})
  assert.deepEqual(writing.value,{body:"56",refinements:["","",""]})
  assert.equal(JSON.parse(writing.calls[1].body).kind,"compose")
  const visual=await simulate({agent:"VisualIntelligence/1",input:[message([image(picture),text("这是什么？")])]})
  assert.deepEqual(JSON.parse(visual.calls[1].body),{kind:"vision",image:picture,text:"这是什么？"})
  assert.equal(visual.frames.at(-1).payload.model,"qwenapp-apple-vqa-siri")
})

test("remote images, multiple images, and unknown attachments are rejected",async()=>{
  for (const parts of [[image("https://example.invalid/fixture")],[image(picture),image(picture)],[{type:"file"}]]) {
    const result=await simulate({input:[message(parts)]})
    assert.equal(result.calls.length,1)
    assert.equal(result.calls[0].body,"{}")
    assert.match(result.value.content,/一张|附件/)
  }
})

test("unrecognized input and network failures end locally without replay",async()=>{
  for (const params of [{body:"{"},{agent:"OtherBrowser"}]) {
    const result=await simulate(params)
    assert.equal(result.calls.length,0)
  }
  const down=await simulate({replies:[]})
  assert.equal(down.calls.length,2)
  assert.ok(down.calls.every(c=>c.url.endsWith("/device/check") && c.body==="{}"))
  assert.match(down.value.content,/私有网络/)
  const limited=await simulate({replies:[[200,{paired:true}],[429,{error:"额度不足"}]]})
  assert.equal(limited.calls.length,2)
  assert.equal(limited.value.content,"额度不足")
})

test("Mac check-only mode ignores speech recognition, skips content and never calls inference",async()=>{
  for (const input of [[message("unrelated dictation")],[message([image(picture),text("unrelated dictation")])]]) {
    const result=await simulate({input,replies:[[200,{paired:true,checkOnly:true}]]})
    assert.equal(result.calls.length,1)
    assert.equal(result.calls[0].url,gateway+"/device/check")
    assert.equal(result.calls[0].body,"{}")
    assert.match(result.value.content,/未调用模型/)
    assert.doesNotMatch(JSON.stringify(result),/unrelated dictation|iVBOR/)
  }
})

test("self-test only verifies the device, including after a cold tunnel reconnect",async()=>{
  const cold=await simulate({input:[message("嘿 Siri，询问千问，桥接自检。")],replies:["timeout",[200,{paired:true}]]})
  assert.equal(cold.calls.length,2)
  assert.ok(cold.calls.every(c=>c.url.endsWith("/device/check") && c.body==="{}"))
  assert.match(cold.value.content,/0.1.3 自检通过/)
  const normal=await simulate({input:[message("桥接自检是什么意思？")]})
  assert.ok(normal.calls.at(-1).url.endsWith("/siri/ask"))
})

test("transient device errors retry once, a question or pair request is never replayed",async()=>{
  const r=await simulate({replies:[{status:502,raw:"not-json"},[200,{paired:true}],"timeout"]})
  assert.deepEqual(r.calls.map(c=>c.url.slice(gateway.length)),["/device/check","/device/check","/siri/ask"])
  assert.match(r.value.content,/提交问题失败.*超时.*未自动重发/)
  const failed=await simulate({initial:"",replies:["timeout"]})
  assert.equal(failed.calls.length,1)
  assert.match(failed.value.content,/申请配对失败/)
})

test("response objects work, diagnostics do not echo private exceptions or non-JSON bodies",async()=>{
  const obj=await simulate({replies:[{status:200,raw:{paired:true}},{status:200,raw:{answer:"test"}}]})
  assert.equal(obj.value.content,"test")
  const tls=await simulate({replies:["TLS error in private-detail"]})
  assert.equal(tls.calls.length,1)
  assert.match(tls.value.content,/校验设备失败.*证书/)
  const html=await simulate({replies:[{status:200,raw:"<html>private-detail</html>"}]})
  assert.match(html.value.content,/回复格式异常/)
  const redirect=await simulate({replies:[{status:302,raw:"private-detail"}]})
  assert.ok(redirect.calls.every(c=>c["auto-redirect"]===false))
  assert.match(redirect.value.content,/拒绝重定向/)
  const storage=await simulate({readThrows:true})
  assert.match(storage.value.content,/读取手机配对信息失败/)
  for (const testCase of [tls,html,redirect,storage]) {
    assert.doesNotMatch(testCase.value.content,/private-detail/)
    assert.equal(testCase.stored,device)
  }
})
