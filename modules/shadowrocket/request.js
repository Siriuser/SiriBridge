// SiriBridge • Shadowrocket request handler. This file contains no device secret.
// Response serialization adapted from SirilLM/siri-llm v1.7.0.
// MIT License
//
// Copyright (c) 2026 baby (Yu9191)
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
(function () {
"use strict"
const gateway = "__BRIDGE__"
const install = "__INSTALL__"
const direct = !/\.ts\.net(?::\d+)?$/i.test(gateway)
const storageKey = "SiriBridgeDevice_v1_" + gateway.split("/")[2]
const SIRI_MODEL_ID = "qwenapp-apple-tqa"
const randomHex = n => Array.from({length:n}, () => Math.floor(Math.random() * 16).toString(16)).join("")

function splitText(text, size) {
	const chars = Array.from(text);
	const chunks = [];
	for (let i = 0; i < chars.length; i += size) chunks.push(chars.slice(i, i + size).join(""));
	return chunks;
}

const SIRI_IMAGE_MODEL_ID="zaodian"
const E = {
	imageInProgress: "session.response.choices[].items[].image_generator_call.in_progress",
	imagePrompt: "session.response.choices[].items[].image_generator_call.prompt.done",
	imageGenerating: "session.response.choices[].items[].image_generator_call.generating",
	imageAdded: "session.response.choices[].items[].image_generator_call.images[].added",
	imageCompleted: "session.response.choices[].items[].image_generator_call.completed",
	sessionCreated: "session.created",
	responseCreated: "session.response.created",
	choiceAdded: "session.response.choices[].added",
	itemAdded: "session.response.choices[].items[].added",
	contentAdded: "session.response.choices[].items[].message.content[].added",
	delta: "session.response.choices[].items[].message.content[].text.value.delta",
	valueDone: "session.response.choices[].items[].message.content[].text.value.done",
	annotationAdded: "session.response.choices[].items[].message.content[].text.annotations[].added",
	contentDone: "session.response.choices[].items[].message.content[].done",
	itemDone: "session.response.choices[].items[].done",
	choiceCompleted: "session.response.choices[].completed",
	choiceDone: "session.response.choices[].done",
	responseDone: "session.response.done",
};

const frame = (name, payload) => `event: ${name}\ndata: ${JSON.stringify({ [name]: payload, type: name })}\n\n`;

const escapeInner = text => JSON.stringify(text).slice(1, -1);

const randomUUID = () => `${randomHex(8)}-${randomHex(4)}-4${randomHex(3)}-${(8 + Math.floor(Math.random() * 4)).toString(16)}${randomHex(3)}-${randomHex(12)}`;

const text = (value, annotations = []) => ({ text: { annotations, value }, type: "text" });
const messageItem = content => ({ type: "message", message: { role: "assistant", content } });

const newSessionId = (uuid = randomUUID) => `sess_${uuid()}`;

function envelope({ continueUrl, now, uuid, session }) {
	const sessionId = session?.id ?? newSessionId(uuid);
	const responseId = `resp_${uuid().replaceAll("-", "")}`;
	const choiceId = session?.choice ?? `choice_${uuid()}`;
	const createdAt = now();
	const created = () =>
		frame(E.sessionCreated, {
			expires_at: createdAt + 600,
			expires_after: { seconds: 600, anchor: "last_active_at" },
			last_active_at: createdAt,
			created_at: createdAt,
			id: sessionId,
			object: "session",
		});
	return {
		opening: () =>
			(session?.resumed ? "" : created()) +
			frame(E.responseCreated, { notices: [], session_id: sessionId, created_at: createdAt, model: SIRI_MODEL_ID, id: responseId, choices: [], object: "session.response" }) +
			frame(E.choiceAdded, { index: 0, choice: { output: [], id: choiceId, continue_url: continueUrl, status: "incomplete" } }),
		closing: (output, model) => {
			const completed = { output, moderation: [], id: choiceId, continue_url: continueUrl, status: "completed" };
			return (
				frame(E.choiceCompleted, { index: 0, choice: completed }) +
				frame(E.choiceDone, { index: 0, choice: completed }) +
				frame(E.responseDone, { notices: [], session_id: sessionId, created_at: now(), model, id: responseId, choices: [completed], object: "session.response" })
			);
		},
	};
}
function createSiriResponse({ continueUrl, summary, contentKey = "content", rest, model = SIRI_MODEL_ID, session, annotations = [], now = () => Math.floor(Date.now() / 1000), uuid = randomUUID }) {
	const shell = envelope({ continueUrl, now, uuid, session });
	const head = `{${JSON.stringify(contentKey)}:"`;
	const members = rest ?? `, "suggestions":["", "", ""], "summary": ${JSON.stringify(summary)}`;
	const cites = Array.isArray(annotations) ? annotations : [];
	let full = "";
	let started = false;
	const deltaFrame = fragment => {
		full += fragment;
		return frame(E.delta, { item_index: 0, choice_index: 0, content_index: 0, delta: fragment });
	};

	return {

		start: () => shell.opening() + frame(E.itemAdded, { choice_index: 0, item: messageItem([]), index: 0 }) + frame(E.contentAdded, { item_index: 0, choice_index: 0, index: 0, content: text("") }),

		delta(chunk) {
			const prefix = started ? "" : head;
			started = true;
			return deltaFrame(prefix + escapeInner(chunk));
		},

		finish() {
			const tail = `${started ? "" : head}"${members}}`;
			started = true;
			const tailFrame = deltaFrame(tail);
			const citationFrames = cites.map((annotation, index) => frame(E.annotationAdded, { annotation, item_index: 0, choice_index: 0, content_index: 0, index })).join("");
			const content = text(full, cites);
			const message = messageItem([content]);
			return (
				tailFrame +
				frame(E.valueDone, { item_index: 0, choice_index: 0, content_index: 0, value: full }) +
				citationFrames +
				frame(E.contentDone, { item_index: 0, choice_index: 0, index: 0, content }) +
				frame(E.itemDone, { choice_index: 0, item: message, index: 0 }) +
				shell.closing([message], model)
			);
		},
	};
}
function buildSiriBody({ text: answer, continueUrl, summary, model, session, annotations, chunkSize = 40 }) {
	const siri = createSiriResponse({ continueUrl, summary, model, session, annotations });
	return siri.start() + splitText(answer, chunkSize).map(chunk => siri.delta(chunk)).join("") + siri.finish();
}
function buildComposeBody({ text: body, refinements, continueUrl, contentKey = "body", session, chunkSize = 40 }) {
	const rest = `, "refinements":[${refinements.map(item => JSON.stringify(item)).join(", ")}]`;
	const siri = createSiriResponse({ continueUrl, contentKey, rest, session });
	return siri.start() + splitText(body, chunkSize).map(chunk => siri.delta(chunk)).join("") + siri.finish();
}

function buildSiriImageBody({ url, width, height, prompt, caption, summary, continueUrl, session, now = () => Math.floor(Date.now() / 1000), uuid = randomUUID }) {
	const shell = envelope({ continueUrl, now, uuid, session });
	const call = (status, fields) => ({ type: "image_generator_call", image_generator_call: { ...fields, status } });
	const finished = call("completed", { tool_name: "image_generator", images: [{ url }], prompt });
	const image = { type: "image_generator_image", image_generator_image: { width, prompt, url, height } };
	const json = JSON.stringify({ content: caption, suggestions: ["", "", ""], summary });
	const message = messageItem([image, text(json)]);
	return (
		shell.opening() +
		frame(E.itemAdded, { choice_index: 0, item: call("completed", { images: [], prompt: "" }), index: 0 }) +
		frame(E.imageInProgress, { item_index: 0, choice_index: 0, item: call("in_progress", { images: [], prompt: "" }) }) +
		frame(E.imagePrompt, { item_index: 0, choice_index: 0, prompt }) +
		frame(E.imageGenerating, { item_index: 0, choice_index: 0, item: call("generating", { images: [], prompt }) }) +
		frame(E.imageAdded, { item_index: 0, image: { url }, choice_index: 0, index: 0 }) +
		frame(E.imageCompleted, { item_index: 0, choice_index: 0, item: finished }) +
		frame(E.itemDone, { choice_index: 0, item: finished, index: 0 }) +
		frame(E.itemAdded, { choice_index: 0, item: messageItem([]), index: 1 }) +
		frame(E.contentAdded, { item_index: 1, choice_index: 0, index: 0, content: image }) +
		frame(E.contentDone, { item_index: 1, choice_index: 0, index: 0, content: image }) +
		frame(E.contentAdded, { item_index: 1, choice_index: 0, index: 1, content: text("") }) +
		frame(E.delta, { item_index: 1, choice_index: 0, content_index: 1, delta: json }) +
		frame(E.valueDone, { item_index: 1, choice_index: 0, content_index: 1, value: json }) +
		frame(E.contentDone, { item_index: 1, choice_index: 0, index: 1, content: text(json) }) +
		frame(E.itemDone, { choice_index: 0, item: message, index: 1 }) +
		shell.closing([finished, message], SIRI_IMAGE_MODEL_ID)
	);
}

let finished = false
let kind = "ask"
let contentKey = "body"
const resumed = /\/v1\/sessions\/([\w-]+)\/responses/.exec($request.url)
const isChoice = v=>typeof v==="string" && /^(?:choice_)?[a-f\d-]{32,36}$/i.test(v)
function reply(answer, result={}) {
  if (finished) return
  const newID=/^sess_[a-f\d-]{36}$/i.test(result.session||"") ? result.session : undefined
  const choice=isChoice(result.choice) ? result.choice : undefined
  const session = resumed ? {id:resumed[1],resumed:true,choice} : newID ? {id:newID,resumed:false,choice} : undefined
  const opts = { text: String(answer), continueUrl: "https://chatgpt.com/", session }
  const refs=(Array.isArray(result.sources)?result.sources:[]).filter(x=>/^https?:\/\//.test(x?.url)).slice(0,10)
    .map((v,index)=>({type:"url_citation",url_citation:{index,title:v.title||v.url,url:v.url}}))
  const hints=Array.isArray(result.refinements)&&result.refinements.length===3?result.refinements:["","",""]
  const summary=Array.from(opts.text.replace(/[*#_`>]/g,"").trim().split(/[。！？!?\n]/)[0]).slice(0,20).join("") || "SiriBridge"
  let body
  if (result.picture && result.picture.url?.startsWith(gateway+"/media/")) {
    body=buildSiriImageBody({...opts,...result.picture,prompt:"绘图",caption:opts.text,summary:"SiriBridge"})
  } else if (kind==="compose") {
    body=buildComposeBody({...opts,contentKey,refinements:hints})
  } else {
    body=buildSiriBody({...opts,summary,annotations:refs,model:kind==="vision"?"qwenapp-apple-vqa-siri":SIRI_MODEL_ID})
  }
  finished=true
  $done({response:{status:200,headers:{"Content-Type":"text/event-stream; charset=utf-8","Cache-Control":"no-store"},body}})
}

function draftBefore(items,index) {
  const prev=items.slice(0,index).filter(x=>x?.type==="message"&&x.message?.role==="assistant").pop()
  const content=prev?.message.content
  const raw=typeof content==="string"?content:Array.isArray(content)?content.map(p=>p?.text||"").join(""):""
  if (!raw || raw.length>24000) return ""
  try {
    const object=JSON.parse(raw)
    if(Array.isArray(object.refinements) && typeof object[contentKey]==="string")return object[contentKey]
  } catch {}
  return ""
}
function localTime(){
  const date=new Date()
  const minutes=-date.getTimezoneOffset()
  const two=x=>String(x).padStart(2,"0")
  return new Date(date.valueOf()+minutes*60000).toISOString().slice(0,19)+(minutes>=0?"+":"-")+two(Math.floor(Math.abs(minutes)/60))+":"+two(Math.abs(minutes)%60)
}

// Only send new headers. Never copy Qwen cookies, account IDs or credentials.
let stage = "解析手机请求"
let sent = false
const expectedFailure=Symbol("SiriBridge")
function failure(reason, retryable=false) {
  return { [expectedFailure]:true,reason,retryable }
}
function networkFailure(error) {
  // Neither the exception nor the URL may be sent to Siri.
  const hint=[error?.code,error?.message,error?.localizedDescription,error].map(v=>String(v||"")).join(" ")
  if (/certificate|trust|ssl|tls|证书|安全连接|-120[0-6]\b/i.test(hint)) return failure("HTTPS 证书或连接异常")
  if (/timeout|timed out|超时|-1001\b/i.test(hint)) return failure("入口连接超时",true)
  if (/dns|resolve|host not found|找不到服务器|-100[36]\b/i.test(hint)) return failure("入口域名解析失败",true)
  if (/offline|not connected to the internet|-1009\b/i.test(hint)) return failure("手机网络离线",true)
  if (/connection lost|reset by peer|-1005\b/i.test(hint)) return failure("入口连接已断开",true)
  return failure(direct?"HTTPS 直连未连通":"私有网络未连通",true)
}
// Only try an explicit network policy after a transient error. Some
// Shadowrocket releases ignore it. Never change the HTTPS host or trust.
let tunnelHint=false
function post(path, device, data, seconds=9, hint=tunnelHint) {
  return new Promise((resolve, reject) => {
    const headers = {"Content-Type":"application/json","X-SiriBridge":"1","X-SiriBridge-Version":"0.3.0"}
    if (device) headers.Authorization = "Bearer " + device
    if (direct && path==="/device/pair") headers["X-SiriBridge-Install"]=install
    if (hint && !direct) headers["X-Surge-Proxy"]="TAILSCALE"
    const opts = {url:gateway + path, headers, body:JSON.stringify(data),
      "auto-redirect":false,timeout:path==="/siri/ask"?94:seconds}
    try {
      $httpClient.post(opts, (error,res,body) => {
        const status = Number(res?.status || res?.statusCode)
        if (!Number.isInteger(status) || status<100 || status>599) return reject(networkFailure(error))
        if (status>=300 && status<400) return reject(failure("已拒绝重定向，请核对服务地址"))
        if (error && status<400) return reject(networkFailure(error))
        try {
          const raw=body ?? res.body
          const value=typeof raw==="string" ? JSON.parse(raw) : raw
          if(!value || typeof value!=="object" || Array.isArray(value)) throw new Error()
          if(status>=400 && !value.error) throw new Error()
          resolve({status,value})
        } catch {
          const reason=status===413 ? "附件过大" : status>=400 ? "HTTP "+status : "入口回复格式异常"
          reject(failure(reason,[502,503,504].includes(status)))
        }
      })
    } catch (err) { reject(networkFailure(err)) }
  })
}

async function checkDevice(key) {
  // Give an idle tunnel a chance to reconnect. Only the empty check is
  // idempotent. Never repeat a pairing request, prompt or model operation.
  const deadline=Date.now()+15000
  const pauses=[800,2200]
  for(let attempt=0; ;attempt++) {
    const seconds=Math.max(1,Math.min(6,Math.floor((deadline-Date.now())/1000)))
    try {
      const explicit=!direct && attempt===1
      const r=await post("/device/check",key,{},seconds,explicit)
      if([502,503,504].includes(r.status)) throw failure("入口转发暂时不可用",true)
      if(r.status===200) tunnelHint=explicit
      return r
    } catch(err) {
      if (!err?.retryable) throw err
      const wait=pauses[attempt]
      if(wait===undefined || Date.now()+wait+1000>deadline)
        throw failure(err.reason+"，已尝试 "+(attempt+1)+" 次。"+(direct?"请检查公网 DNS、端口和直连分流":"请检查小火箭的 Tailscale 和当前分流规则"))
      if(typeof setTimeout==="function")await new Promise(resolve=>setTimeout(resolve,wait))
    }
  }
}

async function run() {
  const body = typeof $request.body==="string" ? JSON.parse($request.body) : $request.body
  const agent = Object.entries($request.headers || {}).find(([n])=>n.toLowerCase()==="user-agent")?.[1] || ""
  const group = String(body?.configuration?.response_configuration_group_id || "")
  if (/^WritingTools/i.test(agent)||/^compose/i.test(group)) {
    kind="compose"
    const field=body?.response_format?.json_schema?.content_property
    if (typeof field==="string"&&/^[A-Za-z][A-Za-z0-9_]{0,40}$/.test(field)&&field!=="refinements") contentKey=field
  } else if (/^VisualIntelligence/i.test(agent)||/visualintelligence/i.test(group)) kind="vision"
  else if (!/^Siri\b/i.test(agent)&&!/^siri\./i.test(group)) return reply("SiriBridge 暂不支持该请求。")
  stage="读取手机配对信息"
  let features={}, status={}
  let key = $persistentStore.read(storageKey)
  if (key) {
    if(typeof key!=="string" || !/^[a-zA-Z0-9_-]{43}$/.test(key)) return reply("设备凭证格式异常，请撤销后重新配对。")
    stage="校验设备"
    const r=await checkDevice(key)
    features=r.value.features||{}
    status=r.value.status||{}
    if (r.status===401) { key=""; $persistentStore.write("",storageKey) }
    else if (r.value.code) return reply("请在 Mac 上核对配对码 " + r.value.code + "，确认后重新提问。")
    else if (r.status!==200 || r.value.paired!==true) return reply("SiriBridge 无法验证设备。")
    else if (r.value.checkOnly===true) return reply("SiriBridge 连接正常。Mac 已开启仅测连接，未调用模型。")
  }
  if (!key) {
    stage="申请配对"
    const r = await post("/device/pair","",{})
    if (r.status!==200 || !/^[a-zA-Z0-9_-]{43}$/.test(r.value.device || "") || !/^\d{6}$/.test(r.value.code || ""))
      return reply(r.value.error || "请在 Mac 上开启配对。")
    stage="保存设备凭证"
    if ($persistentStore.write(r.value.device,storageKey)===false) return reply("设备保存失败，请取消后重试。")
    return reply("配对码 " + r.value.code + "。请在 Mac 上确认后重新提问。本次问题未发送。")
  }
  stage="读取本轮问题"
  // Only a setting made by the owner may pass through to the native extension.
  if (features[kind]===false) {finished=true;return $done({})}
  // Mac holds the history. Never copy user headers or replay media in older messages.
  const items = Array.isArray(body?.input) ? body.input : []
  const last = items.filter(x=>x?.type==="message" && x.message?.role==="user").pop()
  if (!last) return reply("没有识别到问题，请重试。")
  const content = last.message.content
  const parts = typeof content==="string" ? [{text:content}] : content
  if (!Array.isArray(parts)) return reply("暂不支持该附件。")
  const data={kind,text:""}
  for(const part of parts) {
    if (part?.type==="image_url") {
      if (data.image || !/^data:image\/(?:jpeg|png|webp);base64,/.test(part.image_url?.url || "")) return reply("目前只支持一张内嵌照片。")
      data.image=part.image_url.url
    } else if (typeof part?.text==="string") {
      data.text+=(data.text?"\n":"")+part.text
    } else return reply("暂不支持该附件。")
  }
  if (kind==="ask") data.text=data.text.replace(/^\s*(?:(?:嘿|Hey)\s*Siri[,， ]*)?(?:帮我)?(?:问问|询问|问|让|请|用)(?:通义)?千问[，,、：:\s]*/i,"").trim()
  if (!data.text && !data.image) return reply("请再说一次你的问题。")
  if (kind==="ask" && !data.image && /^(?:请)?(?:桥接自检|SiriBridge\s*自检)[。！!？?，,.\s]*$/i.test(data.text))
    return reply("SiriBridge 0.3.0 自检通过。设备已配对，本次未调用模型。")
  if (kind==="ask" && !data.image && /^(?:请)?(?:桥接状态|SiriBridge\s*状态)[。！!？?，,.\s]*$/i.test(data.text))
    return reply("SiriBridge 已连接。"+(status.verified?"模型已验证。":"请在 Mac 验证模型。")+
      (status.memory?"连续对话已开启，当前有 "+(status.sessions||0)+" 段对话。":"已关闭连续对话。")+
      (features.vision&&status.automatic?"识图自动处理。":"")+(features.draw?"绘图已开启。":"绘图已关闭。"))
  const draft=kind==="compose"&&!resumed?draftBefore(items,items.lastIndexOf(last)):""
  if (draft) data.text="上次的正文：\n"+draft+"\n这次的修改要求：\n"+data.text
  if ((kind==="ask"||kind==="vision")&&features.draw===true) {
    if (kind==="ask" && /^(?:请|帮我|请帮我)?(?:画一|画个|画张|画出|生成一[张幅]|生成图片|绘制|创作一幅|draw\b|generate (?:an? )?image\b)/i.test(data.text)) data.kind=data.image?"edit":"draw"
    else if (/^(?:请|帮我|请帮我)?(?:改图|修改这张图|把这张图|编辑图片|改成一张|edit (?:this |the )?image\b)/i.test(data.text)) data.kind="edit"
  }
  // Some Visual Intelligence clients carry a choice instead of the original
  // session in the path. Only forward references matching our own wire format.
  const previous=[body.previous_choice_id,body.configuration?.previous_choice_id,last.previous_choice_id,last.message?.previous_choice_id].find(isChoice)
  if (previous) data.previous=previous
  const inlineSession=body.session_id || body.configuration?.session_id
  data.session=resumed?resumed[1]:/^sess_[a-f\d-]{36}$/i.test(inlineSession||"")?inlineSession:"new"
  data.clock=localTime()
  stage="提交问题"
  sent=true
  const r=await post("/siri/ask",key,data)
  reply(r.value.answer || r.value.error || "本次未取得回答。",r.value)
}
run().catch(err=>{
  const detail=err?.[expectedFailure] ? err.reason : "手机脚本执行异常"
  const note=sent ? "请查看 Mac 最近成功时间，本次未自动重发。" : "本次问题未提交给 Mac。"
  reply("SiriBridge 0.3.0 "+stage+"失败，"+detail+"。"+note)
})
})()
