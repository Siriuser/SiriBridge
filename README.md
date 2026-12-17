# SiriBridge

简体中文 · [English](README.en.md)

让 iPhone 上的 Siri 用你自己的 ChatGPT 订阅回答问题。Mac 运行 Tauri 2 应用，负责 HTTPS 接入、对话上下文和服务选择，模型在云端运行。使用 ChatGPT 订阅时无需单独的模型 API 密钥。

**v0.5.0 预览版** · [公网 HTTPS 直连](docs/DIRECT.md) · [Tailscale 安装与升级](docs/SETUP.md) · [服务策略与网关](docs/SERVER.md) · [手机脚本](modules/shadowrocket/request.js) · [安全报告](SECURITY.md)

> **从旧版升级请注意**　新版本默认自动处理已配对手机提交的图片。图片和后续问题会发给当前模型。想逐张确认或禁用图片，请在 Mac「服务策略」里设置一次并保存，再使用手机。切换到新域名时请导入对应的 0.3.0 手机模块，并为新地址配对一次。

## 两种接入方式

| 方式 | 使用条件 | 运行方式 |
| --- | --- | --- |
| [HTTPS 直连](docs/DIRECT.md) | 家庭公网 IPv4、已解析域名、公网 TCP 443 转发到 Mac 8443 | Mac 自动管理 HTTPS 证书，Shadowrocket 走 DIRECT。可使用外部更新器或内置阿里云 DDNS，无需 Tailscale |
| [Tailscale 私网](docs/SETUP.md) | Mac 上的 Tailscale Serve 和小火箭内置 Tailscale | 只转发到回环端口，无需公网域名、云密钥或路由器端口映射 |

初始不会监听公网端口。选择 **iPhone 接入 → HTTPS 直连** 可以先做只读预检。**配置 DDNS → 检测出口** 无需密钥，DDNS 的只读预检和自动更新需要阿里云 AccessKey。Mac 支持直接更新一条已有的 A 记录，或自动识别同域 CNAME 指向的 A 记录。配置会在重启后保留。两种接入方式都可通过「手机网络检查」在 Safari 连测 30 次。

DDNS 自动通过 Mac 的以太网或 Wi-Fi 直连，公网 IPv4 检测和阿里云读写使用同一张网卡。ChatGPT 沿用原有的系统代理和 Clash 分流。没有可用的物理出口时，本轮不写入。

## 使用体验

1. 在 Mac 点 **Continue with ChatGPT**，在官方页面授权，选支持图片的模型并点 **验证订阅**。会发送一次简短的真实请求。
2. 在 **iPhone 接入** 选择直连或私网并检查连接。在 Shadowrocket 导入这台 Mac 提供的模块。首次请求只申请配对，两端六位码一致时在 Mac 确认一次。
3. 对 Siri 说「问千问，给这只小猫取名叫云朵」，在同一对话里继续问「它叫什么？」。也可用视觉智能拍摄一张卡片，点「询问」，等回答后继续问「中间是什么颜色？」。
4. 关闭窗口后，应用继续在菜单栏运行。Mac 要保持登录、清醒和联网。重新打开应用会沿用服务策略和匹配当前账号与模型的验证状态。退出应用会停止服务并清除会话。

| 功能 | 默认行为 |
| --- | --- |
| Siri 问答、视觉智能、写作工具 | 可分别启用，支持独立提示词、同一会话的追问和写作修改建议 |
| 已配对手机发来的图片 | 直接交给所选模型，支持一张内嵌 JPEG、PNG 或 WebP。也可选择自动只发一次、在 Mac 确认或只允许文字 |
| 对话上下文 | 仅在 Mac 内存保留。文字空闲 60 分钟，原图自首次授权起 2 分钟。分别可设置为 0 取消计时。原图过期后仍可依据文字追问 |
| 会话与活动 | 查看近期请求类型、轮次、结果与耗时，一键清空。未保存对话正文到日志 |
| 联网搜索 | 默认关闭，可按当前账号或模型能力开启，并传递来源 |
| 外部网关、画图与改图 | 默认关闭。可单独指定绘图网关，问答继续走订阅。不会因额度用完或请求失败改走付费接口 |

## 适用范围

- 需要已能使用千问扩展的 iPhone、支持 WebView 脚本的 Shadowrocket 和一台 Mac。每个入口只支持一部已配对手机，同一时间只有一个入口处理提问。脚本依赖第三方请求格式，系统更新可能影响兼容性，无法启用设备原本没有的 Apple 智能功能。
- Shadowrocket 需要信任本机生成的根证书，影响整个系统。此模块只向 HTTPS 解密列表追加 `prod-yabuli.qianwen.com`，只处理指定问答路径。主动关闭接管、未命中脚本或超出模块大小限制时，原始请求可能到达千问。请核对其他已启用模块。
- 设备凭证摘要、登录凭证、服务策略、网关密钥、可选的 DDNS 凭证和证书私钥由 Mac 钥匙串保存。设备凭证本身保存在手机脚本存储。不要分享个人配置、二维码或私网地址。脚本不转发千问 Cookie 或账号请求头。
- 已授权的历史问答和图片可能随追问再次发给模型，会消耗额度。图片可能带有元数据。请核对服务商的保留政策及额外点数设置。订阅功能受 [OpenAI 登录条款](https://openai.com/policies/sign-in-with-chatgpt-terms/)及[预览版限制](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)约束，不读取你在 ChatGPT 中的聊天记录。

## 从源码运行

使用 macOS 13 或更新版本，安装 Xcode 命令行工具、近期稳定版 Rust（含 rustfmt、Clippy）及 Node.js 22.12+。从仓库根目录执行。

```sh
npm ci --prefix apps/desktop
cargo fetch --locked --target "$(rustc -vV | awk '/^host:/ {print $2}')"
./scripts/check.sh
npm --prefix apps/desktop run tauri -- dev
```

检查脚本包含前端类型检查和构建、Node.js 脚本模拟、Rust 格式检查、Clippy 和测试。测试使用合成数据和临时回环端口，不请求 ChatGPT，不需要钥匙串账号。

构建同时支持 Intel 和 Apple 芯片的本地应用。

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
RUSTFLAGS="--remap-path-prefix=$HOME=/build" npm --prefix apps/desktop run tauri -- build --target universal-apple-darwin --bundles app --no-sign
```

产物位于 `target/universal-apple-darwin/release/bundle/macos/`。本机构建没有 Developer ID 签名或 Apple 公证。请从可信源码自行构建，不要为了安装而关闭系统保护。

## 参与项目

提交 Issue 请使用虚构数据。涉及安全问题请先阅读[私密报告指南](SECURITY.md)。项目采用 [MIT 许可证](LICENSE)。响应格式部分改编自 [siri-llm](https://github.com/SirilLM/siri-llm)，基于其 [MIT 许可](modules/shadowrocket/THIRD_PARTY_LICENSE.txt)。本项目与 Apple、OpenAI、Tailscale、Shadowrocket 及上游项目均无官方关联。
