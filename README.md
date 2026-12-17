# SiriBridge

简体中文 · [English](README.en.md)

在自己的 iPhone 上请 Siri 问千问，让 Mac 使用本人授权的 ChatGPT 订阅回答。Mac 运行 Tauri 2 客户端，模型推理在 OpenAI 完成。无需 API 密钥、独立服务器、NAS、端口映射或公网域名。

**v0.1.4 预览版**，适合先用无敏感信息的文字测试。需要 iPhone 本身已有可用的千问扩展、支持内置 Tailscale 的 Shadowrocket，以及一台保持唤醒的 Mac。该模块依赖第三方请求格式，系统或应用更新可能使其失效。它无法启用设备原本没有的 Apple 智能功能。

[在 iPhone 上测试](docs/SETUP.md) · [安全报告](SECURITY.md) · [手机模块源码](modules/shadowrocket/request.js)

## 工作原理

1. 在 Mac 上点 **Continue with ChatGPT**，通过系统浏览器授权。选择模型后点 **验证订阅**。这是一次真实的文字请求，会消耗少量额度。
2. SiriBridge 只监听 `127.0.0.1:17841`，使用 Tailscale Serve 提供私网 HTTPS 入口。手机从这台 Mac 下载模块和脚本。初次提问只用于配对，在 Mac 对照六位码确认。
3. 手机脚本提取最后一条用户消息，以独立的设备令牌访问 Mac。Mac 检查配对、订阅权限和图片授权后，向 OpenAI 发出请求。回复转换成 Siri 可读取的事件流。
4. 关闭窗口后可从菜单栏重新打开。退出应用会停止服务。重新打开后请再次验证订阅。切换账号会清除配对。

| 功能 | 当前范围 |
| --- | --- |
| 文字 | 单轮问答，实验性写作工具适配，不回放历史消息 |
| 图片 | 一张内嵌 JPEG、PNG 或 WebP。需模型声明支持，逐次在 Mac 确认。单次识图，不保留原图用于追问，不生成图片 |
| 设备 | 同时配对一部本人使用的 iPhone，可在 Mac 撤销 |
| 仅测连接 | 由 Mac 暂停手机的模型请求，设备校验仍可用。普通模式显示最近一次等待确认及模型请求耗时 |
| 费用 | 仅使用授权账号的 ChatGPT 计划，无自动付费 API 回退。请检查账号的额外点数设置 |

## 隐私边界

- Shadowrocket 的 HTTPS 解密需要在 iPhone 信任本机生成的根证书。信任范围由系统决定。建议用单独的测试配置，核对所有已启用的模块。此模块只追加 `prod-yabuli.qianwen.com`，脚本只匹配问答路径。模块失效、超限或未命中时，原请求仍可能到达千问。
- 本轮图片会先到达 Mac。在 Mac 点同意才会发给 OpenAI，图片可能含元数据。脚本不复制千问的 Cookie 和登录请求头。应用不记录问答正文，不保证系统、代理或服务商不保留数据。
- Mac 的登录凭证及设备令牌摘要保存在登录钥匙串中。原始设备令牌保存在 Shadowrocket 的脚本存储中。请勿运行不可信的脚本、导出个人配置或分享模块地址。仅在本人设备间使用。
- 此功能受 [OpenAI 登录条款](https://openai.com/policies/sign-in-with-chatgpt-terms/)和[预览版限制](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)约束，无法访问个人 ChatGPT 历史记录。账号资格和可用模型以官方授权结果为准。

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
