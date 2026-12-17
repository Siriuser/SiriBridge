//! Explicit external gateways only. Never pass a ChatGPT access token into this module.
use crate::{
    Result,
    options::{Format, Profile},
    provider::{self, Answer, Question},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use std::time::Duration;

const BAD: &str = "网关返回的响应格式不受支持。";
const MAX_BODY: usize = 12 * 1024 * 1024;
fn auth(req: RequestBuilder, p: &Profile) -> RequestBuilder {
    match p.endpoint.format {
        Format::Azure => req.header("api-key", &p.key),
        Format::Anthropic => req
            .header("x-api-key", &p.key)
            .header("anthropic-version", "2023-06-01"),
        Format::Gemini => req.header("x-goog-api-key", &p.key),
        _ => req.bearer_auth(&p.key),
    }
}
async fn call(req: RequestBuilder, timeout: u64) -> Result<Value> {
    let mut r = req
        .timeout(Duration::from_secs(timeout))
        .send()
        .await
        .map_err(|_| "无法连接网关或已超时，未重发请求。")?;
    if !r.status().is_success() {
        return Err(format!(
            "网关返回 HTTP {}，请检查配置和额度。",
            r.status().as_u16()
        ));
    }
    let mut b = Vec::new();
    while let Some(x) = r.chunk().await.map_err(|_| BAD)? {
        if b.len() + x.len() > MAX_BODY {
            return Err("网关返回内容过大。".into());
        }
        b.extend_from_slice(&x);
    }
    serde_json::from_slice(&b).map_err(|_| BAD.into())
}
pub async fn models(http: &Client, p: &Profile) -> Result<Vec<String>> {
    let v = call(auth(http.get(format!("{}/models", p.endpoint.base)), p), 15).await?;
    let items = v["data"]
        .as_array()
        .or_else(|| v["models"].as_array())
        .ok_or(BAD)?;
    let mut names = items
        .iter()
        .filter_map(|m| m["id"].as_str().or_else(|| m["name"].as_str()))
        .filter(|id| !id.is_empty() && id.len() <= 180)
        .take(500)
        .map(|s| s.trim_start_matches("models/").to_owned())
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    if names.is_empty() {
        return Err("网关没有列出模型，请手动填写。".into());
    }
    Ok(names)
}
pub async fn balance(http: &Client, p: &Profile) -> Result<String> {
    if p.endpoint.format != Format::Deepseek {
        return Err("仅支持兼容 DeepSeek 的余额接口。".into());
    }
    let base = p.endpoint.base.trim_end_matches("/v1");
    let doc = call(auth(http.get(format!("{base}/user/balance")), p), 12).await?;
    let rows = doc["balance_infos"].as_array().ok_or(BAD)?;
    let v = rows
        .iter()
        .filter_map(|r| {
            Some(format!(
                "{} {}",
                r["total_balance"].as_str()?,
                r["currency"].as_str()?
            ))
        })
        .take(4)
        .collect::<Vec<_>>()
        .join(" · ");
    if v.is_empty() || v.len() > 160 {
        return Err(BAD.into());
    }
    Ok(v)
}
fn split_image(url: &str) -> Result<(&str, &str)> {
    url.strip_prefix("data:")
        .and_then(|v| v.split_once(";base64,"))
        .ok_or_else(|| BAD.into())
}
fn gemini_path(model: &str) -> Result<String> {
    let m = model.trim_start_matches("models/");
    if m.is_empty()
        || !m
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err("Gemini 模型名无效。".into());
    }
    Ok(format!("/models/{m}:generateContent"))
}
fn gemini_parts(text: &str, image: Option<&str>) -> Result<Vec<Value>> {
    let mut parts = vec![json!({"text":text})];
    if let Some(img) = image {
        let (mime, b64) = split_image(img)?;
        parts.push(json!({"inlineData":{"mimeType":mime,"data":b64}}))
    }
    Ok(parts)
}
fn prepare(p: &Profile, q: &Question<'_>) -> Result<(String, Value)> {
    let e = &p.endpoint;
    if q.image.is_some() && !e.images {
        return Err("请选用支持图片的模型。".into());
    }
    if q.web() && !e.supports_search() {
        return Err("当前网关不支持搜索。".into());
    }
    let limit = q.settings.max_tokens;
    let api = match e.format {
        Format::Responses => {
            let mut body = provider::request(&e.model, q);
            body["stream"] = json!(false);
            if limit > 0 {
                body["max_output_tokens"] = json!(limit);
            }
            ("/responses".to_owned(), body)
        }
        Format::Anthropic => {
            let mut messages = q.prior();
            let mut parts = vec![json!({"type":"text","text":q.text})];
            if let Some(img) = q.image {
                let (mime, b64) = split_image(img)?;
                parts.push(
                    json!({"type":"image","source":{"type":"base64","media_type":mime,"data":b64}}),
                )
            }
            messages.push(json!({"role":"user","content":parts}));
            let mut body = json!({"model":e.model,"system":q.instructions(),"messages":messages,"max_tokens":if limit>0{limit}else{4096}});
            if q.web() {
                body["tools"] =
                    json!([{"type":"web_search_20250305","name":"web_search","max_uses":5}])
            }
            ("/messages".into(), body)
        }
        Format::Gemini => {
            let mut contents=q.prior().into_iter().map(|t|json!({"role":if t["role"]=="assistant"{"model"}else{"user"},"parts":[{"text":t["content"]}]})).collect::<Vec<_>>();
            contents.push(json!({"role":"user","parts":gemini_parts(q.text,q.image)?}));
            let mut body = json!({"contents":contents,"systemInstruction":{"parts":[{"text":q.instructions()}]}});
            if limit > 0 {
                body["generationConfig"] = json!({"maxOutputTokens":limit})
            }
            if q.web() {
                body["tools"] = json!([{"google_search":{}}])
            }
            (gemini_path(&e.model)?, body)
        }
        _ => {
            let mut messages = vec![json!({"role":"system","content":q.instructions()})];
            messages.extend(q.prior());
            let content = if let Some(image) = q.image {
                json!([{"type":"text","text":q.text},{"type":"image_url","image_url":{"url":image}}])
            } else {
                json!(q.text)
            };
            messages.push(json!({"role":"user","content":content}));
            let mut body = json!({"model":e.model,"messages":messages});
            if limit > 0 {
                body[if e.format == Format::Azure {
                    "max_completion_tokens"
                } else {
                    "max_tokens"
                }] = json!(limit);
            }
            if e.format == Format::Deepseek {
                body["thinking"] = json!({"type":"disabled"});
                if q.web() {
                    body["tools"] =
                        json!([{"type":"deepseek_web_search"},{"type":"deepseek_read_url"}]);
                }
            }
            ("/chat/completions".into(), body)
        }
    };
    Ok(api)
}
fn parse(format: Format, v: &Value) -> Result<Answer> {
    let mut a = Answer::default();
    match format {
        Format::Responses => return provider::completed(v, a),
        Format::Anthropic => {
            for part in v["content"].as_array().ok_or(BAD)? {
                if part["type"] == "text" {
                    a.answer.push_str(part["text"].as_str().unwrap_or(""));
                    a.annotations(&part["citations"]);
                } else if part["type"] == "web_search_tool_result" {
                    a.annotations(&part["content"]);
                }
            }
        }
        Format::Gemini => {
            let c = &v["candidates"][0];
            for item in c["content"]["parts"].as_array().ok_or(BAD)? {
                if item["thought"] != true {
                    a.answer.push_str(item["text"].as_str().unwrap_or(""));
                }
            }
            if let Some(chunks) = c["groundingMetadata"]["groundingChunks"].as_array() {
                for item in chunks {
                    a.cite(&json!({"url":item["web"]["uri"],"title":item["web"]["title"]}));
                }
            }
        }
        _ => {
            let message = &v["choices"][0]["message"];
            a.answer = message["content"].as_str().ok_or(BAD)?.into();
            a.annotations(&message["annotations"]);
        }
    }
    a.finish(false)
}
pub async fn ask(http: &Client, p: &Profile, q: &Question<'_>) -> Result<Answer> {
    let (path, body) = prepare(p, q)?;
    let v = call(
        auth(http.post(format!("{}{path}", p.endpoint.base)), p).json(&body),
        q.settings.timeout,
    )
    .await?;
    parse(p.endpoint.format, &v)?.finish(q.compose)
}

pub struct Picture {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
}
fn picture(encoded: &str) -> Result<Picture> {
    let b = STANDARD.decode(encoded).map_err(|_| BAD)?;
    if b.len() > 8 * 1024 * 1024 {
        return Err("图片超过 8 MiB。".into());
    }
    let (mime, width, height) =
        if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.len() > 24 && b.get(12..16) == Some(b"IHDR") {
            (
                "image/png",
                u32::from_be_bytes(b[16..20].try_into().unwrap()),
                u32::from_be_bytes(b[20..24].try_into().unwrap()),
            )
        } else if b.starts_with(&[255, 216, 255]) {
            let mut i = 2;
            let mut dim = None;
            while i + 9 < b.len() && b[i] == 255 {
                let n = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
                if n < 2 || i + 2 + n > b.len() {
                    break;
                }
                if matches!(b[i+1],0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) && n >= 7 {
                    dim = Some((
                        u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32,
                        u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32,
                    ));
                    break;
                }
                i += n + 2;
            }
            let (w, h) = dim.ok_or(BAD)?;
            ("image/jpeg", w, h)
        } else {
            return Err("请将绘图网关配置为返回 PNG 或 JPEG 的 Base64 数据。".into());
        };
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return Err(BAD.into());
    }
    Ok(Picture {
        bytes: b,
        mime,
        width,
        height,
    })
}
fn art_request(p: &Profile, text: &str, reference: Option<&str>) -> Result<(String, Value)> {
    let e = &p.endpoint;
    if !e.supports_drawing() {
        return Err("未启用绘图网关。".into());
    }
    if e.format == Format::Gemini {
        return Ok((
            gemini_path(&e.drawing)?,
            json!({"contents":[{"role":"user","parts":gemini_parts(text,reference)?}],"generationConfig":{"responseModalities":["IMAGE"]}}),
        ));
    }
    let mut v = json!({"model":e.drawing,"prompt":text});
    if e.format == Format::Grok || !e.drawing.starts_with("gpt-image") {
        v["response_format"] = json!("b64_json");
    }
    if let Some(img) = reference {
        if e.format == Format::Grok {
            v["image"] = json!({"type":"image_url","url":img})
        } else {
            v["images"] = json!([{"image_url":img}]);
        }
        Ok(("/images/edits".into(), v))
    } else {
        Ok(("/images/generations".into(), v))
    }
}
pub async fn draw(
    http: &Client,
    p: &Profile,
    text: &str,
    image: Option<&str>,
    seconds: u64,
) -> Result<Picture> {
    let (path, body) = art_request(p, text, image)?;
    let doc = call(
        auth(http.post(format!("{}{path}", p.endpoint.base)), p).json(&body),
        seconds,
    )
    .await?;
    let raw = if p.endpoint.format == Format::Gemini {
        doc["candidates"][0]["content"]["parts"]
            .as_array()
            .and_then(|parts| {
                parts.iter().filter(|i| i["thought"] != true).find_map(|i| {
                    i.pointer("/inlineData/data")
                        .or_else(|| i.pointer("/inline_data/data"))
                        .and_then(Value::as_str)
                })
            })
    } else {
        doc.pointer("/data/0/b64_json")
            .or_else(|| doc.pointer("/data/0/b64"))
            .and_then(Value::as_str)
    };
    picture(raw.ok_or("绘图网关未返回内嵌图片，已拒绝自动下载外部链接。")?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        memory::Chat,
        options::{Endpoint, Settings},
    };

    fn profile(format: Format) -> Profile {
        Profile {
            key: "synthetic".into(),
            endpoint: Endpoint {
                id: "sample".into(),
                name: "Sample".into(),
                format,
                base: "https://sample.invalid/v1".into(),
                model: "sample".into(),
                drawing: "illustration".into(),
                images: true,
            },
        }
    }

    #[test]
    fn adapters_preserve_roles_and_only_send_the_current_image() {
        let settings = Settings {
            max_tokens: 528,
            ..Settings::default()
        };
        let mut history = Chat::new(false);
        history.push("first".into(), "previous answer".into(), 1);
        let q = Question {
            text: "next",
            image: Some("data:image/png;base64,iVBORw0KGgo="),
            compose: false,
            settings: &settings,
            history: Some(&history),
            clock: None,
        };
        for format in [
            Format::Chat,
            Format::Azure,
            Format::Deepseek,
            Format::Responses,
            Format::Grok,
            Format::Anthropic,
            Format::Gemini,
        ] {
            let p = profile(format);
            let (path, v) = prepare(&p, &q).unwrap();
            let raw = v.to_string();
            assert_eq!(raw.matches("iVBORw0KGgo=").count(), 1);
            assert_eq!(raw.matches("previous answer").count(), 1);
            assert!(!raw.contains("synthetic"));
            match format {
                Format::Anthropic => {
                    assert_eq!(path, "/messages");
                    assert_eq!(v["messages"][1]["role"], "assistant");
                    assert_eq!(
                        v["messages"][2]["content"][1]["source"]["media_type"],
                        "image/png"
                    );
                }
                Format::Gemini => {
                    assert_eq!(path, "/models/sample:generateContent");
                    assert_eq!(v["contents"][1]["role"], "model");
                    assert_eq!(v["generationConfig"]["maxOutputTokens"], 528);
                }
                Format::Responses => {
                    assert_eq!(path, "/responses");
                    assert_eq!(v["stream"], false);
                    assert_eq!(v["input"][1]["role"], "assistant");
                    assert_eq!(v["max_output_tokens"], 528);
                }
                _ => {
                    assert_eq!(path, "/chat/completions");
                    assert_eq!(v["messages"][2]["role"], "assistant");
                    assert_eq!(v["messages"][3]["content"][1]["type"], "image_url");
                    assert_eq!(
                        v[if format == Format::Azure {
                            "max_completion_tokens"
                        } else {
                            "max_tokens"
                        }],
                        528
                    );
                }
            }
        }
    }

    #[test]
    fn distinct_response_formats_keep_user_facing_text_and_safe_sources() {
        let origin = "https://sample.invalid";
        let chat = json!({"choices":[{"message":{"content":"<think>draft</think>blue","annotations":[
            {"url_citation":{"url":origin,"title":"sample"}},{"url":origin},{"url":"javascript:void(0)"}
        ]}}]});
        let gemini = json!({"candidates":[{"content":{"parts":[{"thought":true,"text":"draft"},{"text":"blue"}]},
            "groundingMetadata":{"groundingChunks":[{"web":{"uri":origin}}]}}]});
        let claude = json!({"content":[{"type":"thinking","thinking":"draft"},{"type":"text","text":"blue","citations":[{"url":origin}]}]});
        let responses = json!({"output":[{"type":"message","content":[{"type":"output_text","text":"blue","annotations":[{"url":origin}]}]}]});
        for (format, v) in [
            (Format::Chat, chat),
            (Format::Gemini, gemini),
            (Format::Anthropic, claude),
            (Format::Responses, responses),
        ] {
            let a = parse(format, &v).unwrap();
            assert_eq!(a.answer, "blue");
            assert_eq!(a.sources.len(), 1);
            assert_eq!(a.sources[0].url, origin);
        }
        assert!(parse(Format::Chat, &json!({})).is_err());
    }

    #[test]
    fn drawing_templates_and_writing_suggestions_preserve_mode() {
        let raw = "data:image/png;base64,iVBORw0KGgo=";
        let (_, xai) = art_request(&profile(Format::Grok), "edit", Some(raw)).unwrap();
        assert_eq!(xai["image"]["url"], raw);
        let (_, gemini) = art_request(&profile(Format::Gemini), "edit", Some(raw)).unwrap();
        assert_eq!(
            gemini["contents"][0]["parts"][1]["inlineData"]["data"],
            "iVBORw0KGgo="
        );
        assert!(art_request(&profile(Format::Deepseek), "draw", None).is_err());
        assert!(picture("https://example.invalid").is_err());
        let a = Answer {
            answer: "article\n<<<EDIT>>>\nshorter\nwarmer".into(),
            ..Default::default()
        }
        .finish(true)
        .unwrap();
        assert_eq!(a.answer, "article");
        assert_eq!(a.refinements.len(), 3);
        assert_eq!(a.refinements[1], "warmer");
    }
}
