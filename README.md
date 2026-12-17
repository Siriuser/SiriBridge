# SiriBridge

简体中文 · [English](README.en.md)

SiriBridge 是一个为 Siri 设计的开源 macOS 伴侣应用。目标是让你从自己的 iPhone 提问，在 Mac 上决定由哪个模型回答、是否允许发送图片，以及使用哪种计费方式。

**开发初期。** 目前仓库提供可离线运行的 [Rust 请求检查库](crates/policy/src/lib.rs)和测试。桌面应用、手机配对和模型连接仍在规划中，暂无安装包。运行测试无需账号、密钥或证书。

## 一张照片，两个问题

假设你拍了一张菜单，请 Siri 帮你翻译，随后又问「哪道菜有花生？」第二次问题只有文字，但发送给模型的上下文可能再次包含照片。

SiriBridge 的设计要求在发送前检查**这一轮的完整内容**。如果历史消息带有图片，也需要确认授权。额度用完时该次请求停止，切换到付费接口或其他服务商需要用户另行选择。

## 本地验证

安装支持 Rust 2024 Edition 的稳定版 Rust，在仓库根目录执行以下命令。测试只用模拟状态，不联网。

```sh
cargo test --workspace --frozen
```

提交前运行 [`./scripts/check.sh`](scripts/check.sh)，一次完成格式检查、Clippy 检查和测试。需要安装 rustfmt 和 Clippy。

当前检查库根据调用方提供的状态判断请求能否继续。设备身份核验、真实授权和附件解析尚未实现，不能仅凭客户端提交的状态放行。

## 开发计划

| 组件 | 目标 | 进度 |
| --- | --- | --- |
| Rust 请求检查 | 区分登录与额度授权，检查图片权限和模型能力 | 已有离线测试 |
| Mac 应用 | Tauri 2 菜单栏、连接状态、设备撤销和钥匙串存储 | 计划中 |
| iPhone 配对 | 通过私有连接提交指定任务，使用模拟数据验证手机端适配 | 计划中 |
| ChatGPT 授权 | 在 Mac 上完成官方登录，分别验证文字与图片请求 | 计划中 |

订阅集成只面向已授权用户在 SiriBridge 内发起的任务，不共享账号或提供通用转发服务。支持范围以 [OpenAI 接入条款](https://openai.com/policies/sign-in-with-chatgpt-terms/)和[功能限制](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)为准。使用云端模型时，所选服务商会收到经授权发送的内容。

## 参与项目

欢迎通过 Issues 讨论功能，通过 Pull Requests 提交带测试的修改。请用虚构数据复现问题。涉及账号、个人内容或安全风险时，请先阅读[安全报告指南](SECURITY.md)。

项目的灵感来自 [siri-llm](https://github.com/SirilLM/siri-llm)。SiriBridge 独立开发，与 Apple、OpenAI 及上游项目无官方关联。代码采用 [MIT 许可证](LICENSE)。
