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
const storageKey = "SiriBridgeDevice_v1_" + gateway.split("/")[2]
const SIRI_MODEL_ID = "qwenapp-apple-tqa"
const randomHex = n => Array.from({length:n}, () => Math.floor(Math.random() * 16).toString(16)).join("")

function splitText(text, size) {
	const chars = Array.from(text);
	const chunks = [];
	for (let i = 0; i < chars.length; i += size) chunks.push(chars.slice(i, i + size).join(""));
	return chunks;
}

const E = {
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
	const choiceId = `choice_${uuid()}`;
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

let finished = false
let kind = "ask"
let contentKey = "body"
const resumed = /\/v1\/sessions\/([\w-]+)\/responses/.exec($request.url)
function reply(answer) {
  if (finished) return
  const session = resumed ? { id: resumed[1], resumed: true } : undefined
  const opts = { text: String(answer), continueUrl: "https://chatgpt.com/", session }
  const body = kind === "compose"
    ? buildComposeBody({ ...opts, contentKey, refinements:["","",""] })
    : buildSiriBody({ ...opts, summary:"SiriBridge", model: kind==="vision" ? "qwenapp-apple-vqa-siri" : SIRI_MODEL_ID })
  finished = true
  $done({ response: {status: 200, headers: {"Content-Type":"text/event-stream; charset=utf-8","Cache-Control":"no-store"}, body} })
}

// Only send new headers. Never copy Qwen cookies, account IDs or credentials.
function post(path, device, data) {
  return new Promise((resolve, reject) => {
    const headers = {"Content-Type":"application/json","X-SiriBridge":"1"}
    if (device) headers.Authorization = "Bearer " + device
    $httpClient.post({url:gateway + path, headers, body:JSON.stringify(data), timeout:path==="/siri/ask"?94:6},
      (error,res,body) => {
        if (error || !res) return reject(new Error("unavailable"))
        try {
          const status = Number(res.status || res.statusCode)
          resolve({status, value:JSON.parse(body)})
        } catch { reject(new Error("invalid reply")) }
      })
  })
}

async function run() {
  const body = typeof $request.body==="string" ? JSON.parse($request.body) : $request.body
  const agent = Object.entries($request.headers || {}).find(([n])=>n.toLowerCase()==="user-agent")?.[1] || ""
  const group = String(body?.configuration?.response_configuration_group_id || "")
  if (/^WritingTools/i.test(agent)||/^compose/i.test(group)) {
    kind="compose"
    if (body?.response_format?.json_schema?.content_property==="content") contentKey="content"
  } else if (/^VisualIntelligence/i.test(agent)||/visualintelligence/i.test(group)) kind="vision"
  else if (!/^Siri\b/i.test(agent)&&!/^siri\./i.test(group)) return reply("SiriBridge 暂不支持该请求。")
  let key = $persistentStore.read(storageKey)
  if (key) {
    const r = await post("/device/check",key,{})
    if (r.status===401) { key=""; $persistentStore.write("",storageKey) }
    else if (r.value.code) return reply("请在 Mac 上核对配对码 " + r.value.code + "，确认后重新提问。")
    else if (r.status!==200 || !r.value.paired) return reply("SiriBridge 无法验证设备。")
  }
  if (!key) {
    const r = await post("/device/pair","",{})
    if (!r.value.device || r.status!==200) return reply(r.value.error || "请在 Mac 上开启配对。")
    if ($persistentStore.write(r.value.device,storageKey)===false) return reply("设备保存失败，请取消后重试。")
    return reply("配对码 " + r.value.code + "。请在 Mac 上确认后重新提问。本次问题未发送。")
  }
  // Single turn. Do not replay prior messages or media from the client.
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
  if (kind==="ask") data.text=data.text.replace(/^\s*(?:(?:嘿|Hey)\s*Siri[,， ]*)?(?:帮我)?(?:问问|问|让|请|用)(?:通义)?千问[，,、：:\s]*/i,"").trim()
  if (!data.text && !data.image) return reply("请再说一次你的问题。")
  const r=await post("/siri/ask",key,data)
  reply(r.value.answer || r.value.error || "本次未取得回答。")
}
run().catch(()=>reply("SiriBridge 未能处理本次请求。请检查配对和私有网络。"))
})()
