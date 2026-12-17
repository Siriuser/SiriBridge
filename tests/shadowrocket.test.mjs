import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { test } from "node:test"
import { runInNewContext } from "node:vm"

const gateway = "https://mini.example.ts.net"
const key = "SiriBridgeDevice_v1_mini.example.ts.net"
const device = "D".repeat(43)
const base = "https://prod-yabuli.qianwen.com/v1/sessions/"
const source = file => readFileSync(new URL("../modules/shadowrocket/" + file,import.meta.url),"utf8").replaceAll("__BRIDGE__",gateway).replaceAll("__BRIDGE_HOST__",new URL(gateway).hostname)
const handler = source("request.js").replaceAll("__INSTALL__","")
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
  direct = false,
  waits = [],
  storageWorks = true
}={}) {
  const origin=direct?"https://siri.example.com:8443":gateway
  const code=direct?source("request.js").replaceAll(gateway,origin).replaceAll("__INSTALL__","demo-install"):handler
  const deviceKey=direct?"SiriBridgeDevice_v1_siri.example.com:8443":key
  const storage = new Map([[deviceKey, initial]])
  const calls = []
  const completions = []
  const request = {
    url:base+path, body, method:"POST",
    headers:{"User-Agent":agent,Cookie:"private-cookie",Authorization:"private-auth","X-User":"private-id"}
  }
  await runInNewContext(code,{
    $request:request,
    setTimeout:(callback,ms)=>{waits.push(ms);callback()},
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
  if(!completions[0].response)return {passthrough:true,calls}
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
  assert.equal(last.payload.choices[0].output.at(-1).message.content.at(-1).text.value,full)
  assert.doesNotMatch(JSON.stringify(calls),/private-cookie|private-auth|private-id/)
  assert.ok(calls.every(c=>c.url.startsWith(origin+"/") && c.headers["X-SiriBridge"]==="1"))
  assert.ok(!response.body.includes(device))
  return {value:JSON.parse(full),calls,stored:storage.get(deviceKey),frames}
}

test("module restricts the hostname and only matches response endpoints",()=>{
  const config = source("SiriBridge.sgmodule.in")
  const rule = new RegExp(config.match(/pattern=([^,]+),/)[1])
  assert.equal(config.split("hostname = ")[1].trim(),"%APPEND% prod-yabuli.qianwen.com")
  assert.ok(config.includes("script-path="+gateway+"/client/v1/request.js?v=0.3.0,"))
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
  const {clock,...rest}=JSON.parse(calls[1].body)
  assert.match(clock,/T\d\d:/)
  assert.deepEqual(rest,{kind:"ask",text:"七乘八是多少？",session:"new"})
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
  const {clock,...rest}=JSON.parse(visual.calls[1].body)
  assert.deepEqual(rest,{kind:"vision",image:picture,text:"这是什么？",session:"new"})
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
  assert.equal(down.calls.length,3)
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
  assert.match(cold.value.content,/0.3.0 自检通过/)
  const normal=await simulate({input:[message("桥接自检是什么意思？")]})
  assert.ok(normal.calls.at(-1).url.endsWith("/siri/ask"))
})

test("transient device errors retry before inference, a question or pair request is never replayed",async()=>{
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

test("Siri resumes a Mac-issued session and transmits only the new question",async()=>{
  const session="sess_12345678-1234-4321-abcd-123456789012"
  const first=await simulate({replies:[[200,{paired:true}],[200,{answer:"blue",session,sources:[{url:"https://example.invalid",title:"reference"},{url:"javascript:void(0)"}]}]]})
  assert.equal(first.frames[0].payload.id,session)
  assert.equal(first.frames.at(-1).payload.session_id,session)
  assert.equal(first.frames.filter(f=>f.type.endsWith("annotations[].added")).length,1)
  const next=await simulate({agent:"VisualIntelligence/1",path:session+"/responses",input:[message([image(picture)]),message("blue","assistant"),message("What shape?")]})
  assert.equal(next.frames[0].type,"session.response.created")
  assert.equal(next.frames.at(-1).payload.session_id,session)
  const input=JSON.parse(next.calls[1].body)
  assert.equal(input.session,session)
  assert.equal(input.text,"What shape?")
  assert.equal(input.image,undefined)
  assert.ok(!next.calls[1].body.includes("blue"))
})

test("writing refinements and an explicit previous draft work without old attachments",async()=>{
  const prompt=message(JSON.stringify({article:"previous draft",refinements:["1","2","3"]}),"assistant")
  const edit=await simulate({agent:"WritingTools/1",input:[message([image(picture)]),prompt,message("make formal")],extra:{response_format:{json_schema:{content_property:"article"}}},replies:[[200,{paired:true}],[200,{answer:"edited",refinements:["a","b","c"]}]]})
  assert.deepEqual(edit.value,{article:"edited",refinements:["a","b","c"]})
  assert.ok(edit.calls[1].body.includes("previous draft"))
  assert.ok(!edit.calls[1].body.includes("base64"))
})

test("only explicit feature settings pass through or use the drawing gateway",async()=>{
  const input=[message("画一张海报")]
  const normal=await simulate({input})
  assert.equal(JSON.parse(normal.calls[1].body).kind,"ask")
  const native=await simulate({input,replies:[[200,{paired:true,features:{ask:false}}]]})
  assert.ok(native.passthrough)
  assert.equal(native.calls.length,1)
  const url=gateway+"/media/"+"a".repeat(43)
  const replies=[[200,{paired:true,features:{draw:true}}],[200,{answer:"drawn",picture:{url,width:512,height:512}}]]
  const draw=await simulate({input,replies})
  assert.equal(JSON.parse(draw.calls[1].body).kind,"draw")
  assert.ok(draw.frames.some(f=>f.type.endsWith(".images[].added")&&f.payload.image.url===url))
  const edit=await simulate({input:[message("改图，把底色改成蓝色")],replies})
  assert.equal(JSON.parse(edit.calls[1].body).kind,"edit")
})

test("Visual Intelligence emits the Mac choice and sends only matching-format references on a follow-up",async()=>{
  const session="sess_12345678-1234-4321-abcd-123456789012"
  const choice="choice_11223344-1234-4000-abcd-123456789012"
  const agent="VisualIntelligence/1"
  const first=await simulate({agent,input:[message([image(picture)])],replies:[[200,{paired:true}],[200,{answer:"blue",session,choice}]]})
  assert.equal(first.frames.at(-1).payload.choices[0].id,choice)
  assert.equal(first.frames.find(f=>f.type.endsWith("choices[].added")).payload.choice.id,choice)
  for(const extra of [{previous_choice_id:choice},{configuration:{previous_choice_id:choice}}]){
    const follow=await simulate({agent,path:"sess_apple/responses",input:[message("middle?")],extra})
    const req=JSON.parse(follow.calls.at(-1).body)
    assert.equal(req.session,"sess_apple")
    assert.equal(req.previous,choice)
    assert.equal(req.image,undefined)
  }
  const without=await simulate({agent,extra:{previous_choice_id:"invalid",session_id:session}})
  const data=JSON.parse(without.calls.at(-1).body)
  assert.equal(data.previous,undefined)
  assert.equal(data.session,session)
})

test("paired mobile status stays local and reports the server policy",async()=>{
  const status={verified:true,memory:true,sessions:2,automatic:true}
  const res=await simulate({input:[message("问千问，桥接状态")],replies:[[200,{paired:true,status,features:{vision:true,draw:false}}]]})
  assert.equal(res.calls.length,1)
  assert.match(res.value.content,/2 段对话.*识图自动处理.*绘图已关闭/)
})

test("cold-tunnel delays apply only to safe checks, even if the answer connection drops",async()=>{
  const waits=[]
  const r=await simulate({waits,replies:["-1009",[503,{error:"transient"}],[200,{paired:true}],"connection lost"]})
  assert.deepEqual(waits,[800,2200])
  assert.equal(r.calls.length,4)
  assert.ok(r.calls.slice(0,3).every(c=>c.body==="{}"&&c.url.endsWith("/device/check")&&c.timeout<=6))
  assert.equal(r.calls.filter(c=>c.url.endsWith("/siri/ask")).length,1)
  assert.match(r.value.content,/未自动重发/)
  const bad=await simulate({replies:["-1202"]})
  assert.equal(bad.calls.length,1)
  assert.match(bad.value.content,/证书/)
  const idle=await simulate({replies:["-1006","-1006","-1006"]})
  assert.equal(idle.calls.length,3)
  assert.match(idle.value.content,/域名解析失败.*Tailscale/)
  assert.ok(idle.calls.every(c=>c.body==="{}"))
})

test("fallback only hints TAILSCALE after a failed check and keeps the verified HTTPS host",async()=>{
  const r=await simulate({replies:["connection lost",[200,{paired:true}],[200,{answer:"ok"}]]})
  assert.equal(r.calls[0].headers["X-Surge-Proxy"],undefined)
  assert.equal(r.calls[1].headers["X-Surge-Proxy"],"TAILSCALE")
  assert.equal(r.calls[2].headers["X-Surge-Proxy"],"TAILSCALE")
  assert.deepEqual(r.calls.map(c=>c.url),[gateway+"/device/check",gateway+"/device/check",gateway+"/siri/ask"])
  assert.equal(r.value.content,"ok")
  const normal=await simulate({replies:["-1005","unavailable",[200,{paired:true}],[200,{answer:"ok"}]]})
  assert.equal(normal.calls[2].headers["X-Surge-Proxy"],undefined)
  assert.equal(normal.calls[3].headers["X-Surge-Proxy"],undefined)
  assert.equal(normal.value.content,"ok")
})

test("direct hostname never requests a tunnel on retry and enrollment is isolated",async()=>{
  const first=await simulate({direct:true,initial:"",replies:[[200,{device,code:"123456"}]]})
  assert.equal(first.calls[0].headers["X-SiriBridge-Install"],"demo-install")
  assert.equal(first.stored,device)
  const next=await simulate({direct:true,replies:["timeout",[200,{paired:true}],[200,{answer:"ok"}]]})
  assert.ok(next.calls.every(c=>!c.headers["X-Surge-Proxy"] && !c.headers["X-SiriBridge-Install"]))
  assert.equal(next.calls[2].url,"https://siri.example.com:8443/siri/ask")
  const down=await simulate({direct:true,replies:[]})
  assert.match(down.value.content,/直连/)
  assert.doesNotMatch(down.value.content,/Tailscale|demo-install/)
})
