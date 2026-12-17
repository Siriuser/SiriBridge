//! Preferences are stored in the Mac Keychain. Only redacted endpoint metadata can be
//! returned by settings(). A different URL always requires a new credential.
use crate::{Host, Result, gateway};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Chat,
    Responses,
    Anthropic,
    Azure,
    Gemini,
    Grok,
    Deepseek,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub base: String,
    pub format: Format,
    pub model: String,
    pub images: bool,
    pub drawing: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub endpoint: Endpoint,
    pub key: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Settings {
    pub memory: bool,
    pub search: bool,
    pub chat: bool,
    pub compose: bool,
    pub vision: bool,
    pub text_minutes: u32,
    pub image_minutes: u32,
    pub photo_policy: String,
    pub clock: bool,
    pub timeout: u64,
    pub max_tokens: u32,
    pub chat_prompt: String,
    pub compose_prompt: String,
    pub vision_prompt: String,
    // Empty selects the built-in subscription for conversation, or disables drawing.
    pub route: String,
    pub draw: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            memory: true,
            search: false,
            chat: true,
            compose: true,
            vision: true,
            clock: true,
            text_minutes: 60,
            image_minutes: 2,
            photo_policy: "auto".into(),
            timeout: 60,
            max_tokens: 0,
            chat_prompt: String::new(),
            compose_prompt: String::new(),
            vision_prompt: String::new(),
            route: String::new(),
            draw: String::new(),
        }
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Config {
    pub settings: Settings,
    pub profiles: Vec<Profile>,
}
impl Config {
    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.endpoint.id == id)
    }
    pub fn active(&self) -> Result<Option<&Profile>> {
        if self.settings.route.is_empty() {
            return Ok(None);
        }
        self.get(&self.settings.route)
            .map(Some)
            .ok_or_else(|| "所选网关已移除，请重新选择。".into())
    }
    pub fn label(&self) -> String {
        self.get(&self.settings.route).map_or_else(
            || "ChatGPT 订阅".into(),
            |g| format!("{} · {}", g.endpoint.name, g.endpoint.model),
        )
    }
    fn validate(&self) -> Result<()> {
        let s = &self.settings;
        if !matches!(
            s.photo_policy.as_str(),
            "auto" | "confirm" | "once" | "block"
        ) || s.text_minutes > 525600
            || s.image_minutes > 525600
        {
            return Err("保存时间或图片规则无效。".into());
        }
        if !(10..=90).contains(&s.timeout)
            || s.max_tokens > 100_000
            || [&s.chat_prompt, &s.vision_prompt, &s.compose_prompt]
                .iter()
                .any(|x| x.len() > 8000)
        {
            return Err("请检查等待时间、输出限制和提示词长度。".into());
        }
        if let Some(p) = self.active()? {
            if p.endpoint.model.is_empty() {
                return Err("请填写网关对话模型名。".into());
            }
            if s.search && !p.endpoint.supports_search() {
                return Err("这个网关格式未启用原生搜索，请先关闭搜索。".into());
            }
        }
        if !s.draw.is_empty()
            && !self
                .get(&s.draw)
                .is_some_and(|p| p.endpoint.supports_drawing())
        {
            return Err("请为绘图选择支持图片生成且已填写绘图模型的网关。".into());
        }
        Ok(())
    }
    fn put(&mut self, mut endpoint: Endpoint, key: String) -> Result<String> {
        endpoint.base = endpoint.base.trim().trim_end_matches('/').to_owned();
        endpoint.name = endpoint.name.trim().to_owned();
        endpoint.model = endpoint.model.trim().to_owned();
        endpoint.drawing = endpoint.drawing.trim().to_owned();
        let url = url::Url::parse(&endpoint.base).map_err(|_| "请输入 HTTPS API 根地址。")?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || endpoint.base.len() > 512
            || endpoint.base.contains('\\')
            || endpoint.base.chars().any(char::is_whitespace)
            || endpoint.name.is_empty()
            || endpoint.name.len() > 90
            || endpoint.model.len() > 180
            || endpoint.drawing.len() > 180
        {
            return Err("请使用不带账号、参数、密钥或片段的 HTTPS 地址，并检查名称长度。".into());
        }
        if key.len() > 4096 || !key.bytes().all(|x| x.is_ascii_graphic()) {
            return Err("网关密钥格式无效。".into());
        }
        if endpoint.id.is_empty() {
            if self.profiles.len() >= 24 {
                return Err("最多保存 24 个网关。".into());
            }
            if key.is_empty() {
                return Err("请在 Mac 输入网关密钥。".into());
            }
            endpoint.id = Uuid::new_v4().to_string();
            self.profiles.push(Profile {
                endpoint: endpoint.clone(),
                key,
            });
        } else {
            let p = self
                .profiles
                .iter_mut()
                .find(|p| p.endpoint.id == endpoint.id)
                .ok_or("网关已移除。")?;
            if key.is_empty()
                && (p.endpoint.base != endpoint.base || p.endpoint.format != endpoint.format)
            {
                return Err("更换地址或格式时请重新输入对应密钥。".into());
            }
            if !key.is_empty() {
                p.key = key;
            }
            p.endpoint = endpoint.clone()
        }
        self.validate()?;
        Ok(endpoint.id)
    }
}
impl Endpoint {
    pub fn supports_search(&self) -> bool {
        matches!(
            self.format,
            Format::Responses | Format::Anthropic | Format::Gemini
        ) || (self.format == Format::Deepseek && self.model.starts_with("deepseek-flash"))
    }
    pub fn supports_drawing(&self) -> bool {
        !self.drawing.is_empty()
            && matches!(
                self.format,
                Format::Chat | Format::Responses | Format::Gemini | Format::Grok | Format::Azure
            )
    }
}
#[derive(Serialize)]
pub struct Panel {
    settings: Settings,
    profiles: Vec<Endpoint>,
}

#[tauri::command]
pub async fn settings(h: Host<'_>) -> Result<Panel> {
    let s = h.state.lock().await;
    let c = &s.vault.config;
    Ok(Panel {
        settings: c.settings.clone(),
        profiles: c.profiles.iter().map(|p| p.endpoint.clone()).collect(),
    })
}
#[tauri::command]
pub async fn save_settings(h: Host<'_>, settings: Settings) -> Result<()> {
    let _gate = h.access.try_acquire().map_err(|_| crate::BUSY)?;
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    let changed = settings.route != v.config.settings.route;
    v.config.settings = settings;
    if changed {
        v.validated = None
    }
    v.config.validate()?;
    s.store(v)?;
    s.phone.clear();
    if changed {
        s.verified = false;
        s.latency = None;
    }
    Ok(())
}
#[tauri::command]
pub async fn put_profile(h: Host<'_>, endpoint: Endpoint, key: String) -> Result<String> {
    let _gate = h.access.try_acquire().map_err(|_| crate::BUSY)?;
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    let id = v.config.put(endpoint, key)?;
    let changed = v.config.settings.route == id;
    let drawing_changed = v.config.settings.draw == id;
    if changed {
        v.validated = None
    }
    s.store(v)?;
    if changed {
        s.verified = false;
        s.latency = None;
    }
    if changed || drawing_changed {
        s.phone.clear();
    }
    Ok(id)
}
#[tauri::command]
pub async fn delete_profile(h: Host<'_>, id: String) -> Result<()> {
    let _gate = h.access.try_acquire().map_err(|_| crate::BUSY)?;
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    if v.config.settings.draw == id || v.config.settings.route == id {
        return Err("请先切换使用中的网关。".into());
    }
    v.config.profiles.retain(|p| p.endpoint.id != id);
    s.store(v)
}
#[tauri::command]
pub async fn profile_models(h: Host<'_>, id: String) -> Result<Vec<String>> {
    let p = h
        .state
        .lock()
        .await
        .vault
        .config
        .get(&id)
        .cloned()
        .ok_or("请先保存网关。")?;
    gateway::models(&h.http, &p).await
}
#[tauri::command]
pub async fn balance(h: Host<'_>, id: String) -> Result<String> {
    let p = h
        .state
        .lock()
        .await
        .vault
        .config
        .get(&id)
        .cloned()
        .ok_or("请先保存网关。")?;
    gateway::balance(&h.http, &p).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subscription_never_supplies_gateway_credentials() {
        let mut c = Config::default();
        let mut e = Endpoint {
            id: String::new(),
            name: "Fixture".into(),
            base: "https://example.invalid/v1".into(),
            format: Format::Chat,
            model: "mock".into(),
            images: true,
            drawing: String::new(),
        };
        assert!(c.put(e.clone(), String::new()).is_err());
        e.id = c.put(e.clone(), "fake".into()).unwrap();
        assert!(c.active().unwrap().is_none());
        e.base = "https://other.invalid/v1".into();
        assert!(c.put(e.clone(), String::new()).is_err());
        e.base = "http://example.invalid".into();
        assert!(c.put(e.clone(), "fake".into()).is_err());
        c.settings.route = e.id.clone();
        c.settings.search = true;
        assert!(c.validate().is_err());
        c.settings.route = "missing".into();
        assert!(c.active().is_err());
        c.settings.route.clear();
        c.settings.draw = e.id;
        assert!(c.validate().is_err());
    }
}
