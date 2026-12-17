# SiriBridge 真机测试

先用虚构问题测试。不要把真实域名、密钥、证书、配对码、账号截图或抓包发到 GitHub。下文的 `mini.example.ts.net` 为示例，请换成本机完整域名。

## 1 · 确认前提

- iPhone 已有可用的千问扩展，能把「问千问」交给该扩展。设备、地区或系统不提供这个入口时，先停在 Mac 验证阶段，无需安装根证书。
- Mac 已运行 [SiriBridge](../README.md)，并在「ChatGPT」页通过 **验证订阅**。测试会使用少量订阅额度。若授权页没有使用订阅的选项，请核对 [OpenAI 支持范围](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)和账号资格。
- Mac 能访问 OpenAI，测试期间保持唤醒。iPhone 使用支持内置 Tailscale 的 [Shadowrocket](https://apps.apple.com/sg/app/shadowrocket/id932747118)。

## 2 · 在 Mac 开启私网 HTTPS

1. 安装 [Tailscale 官方 macOS 客户端](https://tailscale.com/docs/install/mac)，按系统提示允许其网络扩展和 VPN 配置。登录自己的私网。以下命令使用官网独立版的可执行路径。
2. 在 [Machines](https://login.tailscale.com/admin/machines) 更改机器名称，确保它不含个人信息。在 [DNS](https://login.tailscale.com/admin/dns) 中确认 MagicDNS 和 HTTPS Certificates 已启用。[证书透明度日志会公开申请证书的域名](https://tailscale.com/docs/how-to/set-up-https-certificates)，包括机器名和尾网 DNS 名。介意此公开记录时，请勿签发。
3. 按 [Tailscale 访问控制文档](https://tailscale.com/docs/features/access-control) 限制只有自己的测试设备能访问 Mac 的 TCP 443。注意检查已有的宽泛放行规则。不要启用 Funnel 或配置路由器端口转发。
4. 先确认本机服务可用，再查看已有的私网转发配置。自 v0.1.1 起，客户端的私网检查直连 Tailscale，不经系统 HTTP 或 SOCKS 代理。ChatGPT 继续使用原有网络设置。

```sh
TS=/Applications/Tailscale.app/Contents/MacOS/Tailscale
curl -fsS http://127.0.0.1:17841/health
"$TS" serve status
```

只在 443 未被使用且未启用公共入口时，运行 [Serve](https://tailscale.com/docs/reference/tailscale-cli/serve)。已有服务时请保留原配置，另选未占用的 HTTPS 端口，并同步修改访问规则。

```sh
"$TS" serve --bg --https=443 http://127.0.0.1:17841
```

在 SiriBridge 的「iPhone 接入」粘贴输出中的 HTTPS 地址，如 `https://mini.example.ts.net`，点 **检查连接**。这里只填站点地址，不带 `/health`、模块路径或参数。应用通过随机实例标识检查是否连回同一个服务。首次签发证书可能需要等待。

## 3 · iPhone 加入同一私网

1. 使用自己 iPhone 的浏览器打开 [Tailscale 密钥管理页](https://login.tailscale.com/admin/settings/keys)，按需创建[一次性 Auth key](https://tailscale.com/docs/features/access-control/auth-keys)。关闭 Reusable，设置短有效期。此密钥能把设备加入你的网络，只填入受信任的本机客户端。
2. 在 Shadowrocket 的设置中找到 **Tailscale**，输入密钥并启用。出口节点留空，无需子网路由。开启 Shadowrocket，避免同时启动另一个 iOS VPN。若管理端要求审批，核对新设备确实是自己的手机再允许。
3. 使用手机 Safari 打开 `https://mini.example.ts.net/health`。正常应看到 `service` 为 `SiriBridge`。若需要分流，按[社区手册的 Tailscale 说明](https://github.com/LOWERTOP/Shadowrocket/wiki/)添加精确规则 `DOMAIN,mini.example.ts.net,TAILSCALE`，放在宽泛代理规则之前。检查是否有绕过 `100.64.0.0/10` 的 TUN 规则。不要把私网域名加入 HTTPS 解密。

从 0.1.2 开始，SiriBridge 模块自带仅针对这台 Mac 完整域名的 TAILSCALE 规则。首次下载仍需手机已经连通私网。健康页提示 TLS 错误时，请勿忽略证书警告。检查 Tailscale 在线状态和域名分流，确认私网域名未被解密。Mac 的系统代理设置与手机的 Shadowrocket 分开排查。

## 4 · 限制 HTTPS 解密范围

先复制一份当前配置作为测试配置，核对会一同启用的全局模块、脚本和 HTTPS 解密主机列表。根证书的信任具有系统级影响，其他脚本也可能访问本机脚本存储。请先审阅[模块模板](../modules/shadowrocket/SiriBridge.sgmodule.in)和[脚本](../modules/shadowrocket/request.js)。

1. 如接受风险，在 Shadowrocket 当前测试配置的 **HTTPS 解密** 中使用本机生成的证书，按 iOS 提示安装。只信任你自己生成、私钥留在自己手机上的证书。不要下载第三方证书、共享私钥或关闭上游 TLS 校验。
2. 按 [Apple 的说明](https://support.apple.com/zh-cn/102390)，在「设置 → 通用 → 关于本机 → 证书信任设置」确认对应证书。开启测试配置的 HTTPS 解密。仅允许 `prod-yabuli.qianwen.com`，勿使用通配符。该域名下其他 HTTPS 流量也可能被解密，脚本自身只处理问答路径。
3. 在 Mac 点 **开始配对**。将二维码里的模块 URL 复制到 Shadowrocket「配置 → 模块」添加并启用。扫码打开文本时复制网址即可。确认脚本来自这台 Mac，关闭其他处理千问的模块。配对窗口为 5 分钟，超时可重新开启。

在小火箭「配置 → 本地文件」中，带 ✓ 的那一行就是当前配置，入口在该行右侧的 ⓘ。若手机已有本机签发且仍受信任的证书，不用重新生成。请勿从公共模块中安装证书。

## 5 · 区分配对和真实回复

- 说「嘿 Siri，问千问，测试配对」。脚本只申请配对，不会向 Mac 转发该问题。必须看到 Siri 和 Mac 上出现**相同的六位码**，再在 Mac 点 **确认配对**。看不到代码、代码不符或不是自己发起时，请取消。
- 重新说「嘿 Siri，问千问，七乘八是多少」。同时检查 **最近成功** 时间是否更新。只有普通的「56」无法证明经过了 SiriBridge。脚本未运行、URL 未匹配或请求超限时，系统可能直接访问千问。
- 可选识图测试仅使用无隐私的自制图片。先确认所选模型支持图片。单次只接收一张内嵌 JPEG、PNG 或 WebP，整条请求最多 4 MiB，图片数据 URL 最长 3,950,000 字节。图片先进入 Mac，须在 25 秒内明确批准才发送到 OpenAI。可先选拒绝检查流程。只问后续问题不会再次发送上一轮图片。

### 先看首次识图结果

在 iPhone 上新开一个「视觉智能」画面，只对准无隐私的测试卡片。点一次「询问」，在 Mac 确认后等手机显示第一条回答。此时再输入文字，有可能已经是另一条只含文字的追问。SiriBridge 不缓存原图，也不复用前一次的模型回答，不能在追问中重新查看原图。0.1.4 会为这类消息单独提示缺少照片，不触发新的模型请求。

## 已配对设备升级到 Mac 0.1.4 与手机模块 0.1.3

1. 在同一台 Mac 打开新版本。更新小火箭里现有的 SiriBridge 模块，重新编译使用中的配置。原私网地址和手机脚本存储未变时，无需撤销配对。已配对的 Mac 页面也可复制模块地址。
2. 核对模块版本 0.1.3 和脚本网址末尾的 `request.js?v=0.1.3`。可按[社区手册](https://wiki.repcz.link/shadowrocket/advance/)在「脚本 URL」里检查资源是否下载成功。更新意外失败时，不要只看模块开关。
3. 在 Mac 的「iPhone 接入」点 **仅测连接**，看到开启提示后再对 Siri 说「问千问，测试连接」。新脚本只核验设备，不传本次问题。旧脚本可能仍将问题传到 Mac，Mac 会直接给出固定回复。此时只更新 **设备校验**。这个开关只控制来自已配对手机的请求，不能阻止未命中的问题由千问直接回答。
4. 自检完点 **关闭仅测连接**。开关在本次运行内有效，重启或切换账号后应重新确认状态。正常问答前请验证订阅。不要依赖语音识别固定口令来限制开销，口令识别有误可能触发真实请求。
5. 设备校验遇到网络中断时最多重试一次。配对和模型请求不会自动重发。

## 故障定位与关闭

| 现象 | 检查项 |
| --- | --- |
| Mac 验证失败 | 检查模型可用性、账号授权和用量。应用不会改用 API 密钥。 |
| Mac 通过，手机打不开健康页 | 同一私网、设备在线、访问策略、分流规则和证书签发状态。不要忽略证书错误。 |
| 能打开健康页但没有配对码 | 检查千问入口、正在使用的配置、证书信任、模块启用和脚本下载。避免导出含个人请求的日志。 |
| 设备校验时间没有更新 | 核对脚本版本、Tailscale 和模块分流。只有成功验证已配对凭证才更新此时间。 |
| 设备校验更新，但模型请求没有更新 | 自检时属于正常行为。实际提问请看 Siri 提示，检查附件格式和订阅验证状态。 |
| Mac 有请求但无成功 | 检查订阅重新验证、网络、图片确认和限流。每次只处理一个请求。 |
| 最近成功更新、手机仍提示错误 | Mac 已收到模型回复。新版本把最近一轮的图片确认和模型请求耗时分开显示。两者均不含手机上传和呈现时间。检查手机回包和等待时间，不要反复提交同一问题。 |
| 换机或脚本存储损坏 | Mac 撤销原配对，重新导入对应模块、重新配对。迁移到另一台 Mac 时重新登录，不复制钥匙串。 |

测试结束后在 Mac **撤销配对**，在 Shadowrocket 停用并删除测试模块，关闭测试用 HTTPS 解密，移除仅用于本次测试的根证书和描述文件。不要移除其他服务正在使用的证书。若不再使用，移除临时 Tailscale 设备、撤销未使用的密钥，并在 SiriBridge 中退出 ChatGPT。

菜单栏的 **退出并停止服务** 会停止本机监听。后台 Serve 配置独立存在，需要单独关闭。只移除本次创建的转发，保留其他服务。

```sh
TS=/Applications/Tailscale.app/Contents/MacOS/Tailscale
"$TS" serve --https=443 http://127.0.0.1:17841 off
"$TS" serve status
```
