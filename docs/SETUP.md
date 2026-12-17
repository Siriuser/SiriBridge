# SiriBridge · Tailscale 私网接入

如使用家庭公网 IPv4 和阿里云 DDNS，请转到[HTTPS 直连指南](DIRECT.md)。直连无需安装或启动 Tailscale，手机解密范围与本页第 4 节相同。

先用虚构问题测试。不要把真实域名、密钥、证书、配对码、账号截图或抓包发到 GitHub。下文的 `mini.example.ts.net` 为示例，请换成本机完整域名。

## 1 · 确认前提

- iPhone 已有可用的千问扩展，能把「问千问」交给该扩展。设备、地区或系统不提供这个入口时，先停在 Mac 验证阶段，无需安装根证书。
- Mac 已运行 [SiriBridge](../README.md)，并在「模型连接」页通过 **验证订阅**。测试会使用少量订阅额度。若授权页没有使用订阅的选项，请核对 [OpenAI 支持范围](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)和账号资格。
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
- 识图请用无隐私的卡片。确认已选支持图片的模型，再检查 **服务策略 → 图片授权**。默认自动处理已配对手机的照片。每次接收一张内嵌 JPEG、PNG 或 WebP，整条请求最多 4 MiB，图片数据 URL 最长 3,950,000 字节。

### 连续提问

1. 在 Mac **服务策略** 保持「连续对话」开启。默认选择「自动允许」，不用有人守在 Mac 前。保存设置会结束现有对话。
2. 打开视觉智能，对准测试卡片点「询问」。等第一次结果出现，在同一画面输入「中间的图形是什么颜色？下面的编号呢？」。要验证原图复用，可询问首轮没提到的细节。关闭原画面、换话题或另起一轮 Siri 都可能新建会话。
3. 在 Mac **会话与活动** 查看这两次是否分别显示「第 1 轮」「第 2 轮」。这里也能查看原图剩余时间和清空上下文。原图过期后只参考对话里的文字。详见[服务策略](SERVER.md)。
4. 文字测试可以先说「问千问，我给小猫取名叫云朵，只回复记住了」，再在原对话中问「小猫叫什么？」。普通提问都可能使用额度。

## 从 0.1.x 升级

1. 在原 Mac 启动 0.5.1。如 macOS 提示访问钥匙串，核对应用和条目归属。确认 **服务策略** 里的图片规则，按需修改并保存。旧版未保存验证结果，在 **模型连接** 点一次 **验证订阅**。此后使用同一账号与模型时重启可恢复上次验证。失效的登录仍需重新授权。
2. 在 Shadowrocket「配置 → 模块」更新现有 SiriBridge，再编译并使用当前配置。私网地址和脚本存储未变时无需重新配对、安装证书或更改分流。Mac「iPhone 接入」也可复制模块地址。
3. 核对模块版本和脚本 URL 末尾的 `request.js?v=0.3.0`。可按[社区手册](https://wiki.repcz.link/shadowrocket/advance/)检查下载。只有新脚本能传递追问会话，旧版按单轮处理。**以 Mac「iPhone 接入」最近一次设备校验报告的手机模块版本为准。**
4. 若只想检查连接，先在 Mac 打开 **仅测连接** 再说「问千问，测试连接」。新脚本只校验设备，旧脚本可能仍将问题传到 Mac，Mac 直接返回固定回复。此时只更新 **设备校验**。若脚本未命中，原请求仍有可能发给千问。
5. 自检完点 **关闭仅测连接**。此临时开关只在本次运行内有效。0.2.2 在私网中断时为隧道重连留出时间，只对不含问题的设备校验最多重试两次，配对与模型请求不会自动重发。

## 私网偶尔卡住时

Mac 0.5.1 仍兼容原有 0.2.2 私网模块。仅升级 Mac 无需重装模块、重新登录或撤销配对。这个检查不需要模型连接，不发送对话内容，也不会更改服务策略。

1. 在 SiriBridge **iPhone 接入 → 手机网络检查** 打开二维码。在 iPhone 扫码，或在已有的健康页地址 `/health` 后加 `/check`。
2. 在 Safari 点 **开始检查**，保持页面在前台。手机依次访问 30 次同一台 Mac 的 `/health`，每次最多等 4 秒。切到后台会停止检查。结果只留在页面中，不包含服务地址、配对信息或问题内容。计时从首次成功加载页面之后开始。
3. 记录成功次数和超时次数即可。若页面本身打不开，也算连接异常。可以在两种网络上对照。这个测试覆盖 Safari 到 Mac 的路径，无法代替 Shadowrocket 脚本和真实 Siri 测试。

可选的 Mac 对照工具适用于官网独立版 Tailscale、Serve 443 端口和 Python 3.9+。在仓库根目录运行，或在 Finder 打开 [check-tailnet.command](../scripts/check-tailnet.command)。

```sh
./scripts/check-tailnet.command --check --repeat 30
```

它使用私网域名解析和固定的本机 Tailscale IPv4 各检查 30 次，两者都验证原域名的 HTTPS 证书与实例标识。只在 Mac 执行，无法证明手机端可达。普通 Tailscale 延迟探测和加密隧道中的 IP 测试作用不同，详见 [Tailscale 的说明](https://tailscale.com/docs/reference/ping-types)。

仅当想排查手机的域名解析或 IPv6 路径时，去掉 `--check`，并在固定地址检查全部通过后输入 `y`，可把一个可撤销的路由模块正文复制到剪贴板。它只包含当前 Mac 的私网域名、单个 IPv4 的 TAILSCALE 分流和本地 Hosts 映射。**剪贴板内容含个人私网信息，不要分享。** 在小火箭中新建本地模块粘贴该内容，保留原 SiriBridge 模块。客户端对模块内 Hosts 的支持可能不同，请核对编译后的配置。没有改善时停用新增模块。固定映射无法解决隧道本身不稳定的问题，地址变化后需要重新生成。

## 脚本网络与 Safari 结果不同

Safari 能打开健康页时，若小火箭脚本仍提示「校验设备失败」，请核对使用中的配置包含精确的 TAILSCALE 分流规则，且没有其他同名模块覆盖。0.2.2 优先按原规则校验设备，遇到短暂网络故障才等待重试。第二次校验使用 [NSNanoCat/util 中的 Shadowrocket 策略头写法](https://github.com/NSNanoCat/util/blob/main/README.md)提示选择 TAILSCALE，具体行为取决于客户端版本。成功时本轮模型请求沿用同一方式。第三次校验回到普通分流。全程使用同一个私网 HTTPS 地址和证书校验。失败不会自动更换代理、关闭证书检查或重发模型请求。

## 故障定位与关闭

| 现象 | 检查项 |
| --- | --- |
| Mac 验证失败 | 检查模型可用性、账号授权和用量。应用不会改用 API 密钥。 |
| Mac 通过，手机打不开健康页 | 同一私网、设备在线、访问策略、分流规则和证书签发状态。不要忽略证书错误。 |
| 能打开健康页但没有配对码 | 检查千问入口、正在使用的配置、证书信任、模块启用和脚本下载。避免导出含个人请求的日志。 |
| 闲置一段时间后，首次提问提示私网未连通 | 到小火箭内置 Tailscale 检查 Mac 的延迟。若开启该页面后恢复，尝试关闭该页的低电量模式，可能增加耗电。参阅 [Shadowrocket 更新说明](https://apps.apple.com/sg/app/shadowrocket/id932747118)和[社区手册](https://github.com/LOWERTOP/Shadowrocket/wiki)。无需重新配对。 |
| 设备校验时间没有更新 | 核对脚本版本、Tailscale 和模块分流。只有成功验证已配对凭证才更新此时间。 |
| 设备校验更新，但模型请求没有更新 | 自检时属于正常行为。实际提问请看 Siri 提示，检查附件格式和订阅验证状态。 |
| 追问没有第 2 轮 | 检查最新校验报告的手机模块版本、连续对话开关、会话是否过期。确保同一界面已显示首个回答，未切换服务或清空记录。 |
| Mac 有请求但无成功 | 检查所选服务授权、网络、图片策略和限流。每次只处理一个请求。 |
| 最近成功更新、手机仍提示错误 | Mac 已收到模型回复。新版本把最近一轮的图片确认和模型请求耗时分开显示。两者均不含手机上传和呈现时间。检查手机回包和等待时间，不要反复提交同一问题。 |
| 换机或脚本存储损坏 | Mac 撤销原配对，重新导入对应模块、重新配对。迁移到另一台 Mac 时重新登录，不复制钥匙串。 |

测试结束后在 Mac **撤销配对**，在 Shadowrocket 停用并删除测试模块，关闭测试用 HTTPS 解密，移除仅用于本次测试的根证书和描述文件。不要移除其他服务正在使用的证书。若不再使用，移除临时 Tailscale 设备、撤销未使用的密钥，并在 SiriBridge 中退出 ChatGPT。

菜单栏的 **退出并停止服务** 会停止本机监听。后台 Serve 配置独立存在，需要单独关闭。只移除本次创建的转发，保留其他服务。

```sh
TS=/Applications/Tailscale.app/Contents/MacOS/Tailscale
"$TS" serve --https=443 http://127.0.0.1:17841 off
"$TS" serve status
```
