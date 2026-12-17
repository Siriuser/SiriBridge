# 安全报告 · Security policy

## 私下报告

公网部署请使用自己管理的域名。请勿上传个人的安装链接、域名、IP、云密钥、证书私钥、ACME 账户、路由器配置、钥匙串导出或临时图片链接。公网 /health 是用于连通检查的公开接口。不要将回环服务直接暴露在公网。

发现可能泄露内容、绕过设备授权或意外产生费用的问题时，请使用 [GitHub 私密漏洞报告](https://github.com/Siriuser/SiriBridge/security/advisories/new)。请附上提交版本、预期行为、实际行为和使用虚构数据的最小复现步骤。

请勿把令牌、Cookie、私钥、配对二维码、设备标识、私人域名、原始日志、抓包或真实照片提交到仓库、公开讨论区或漏洞报告。若凭证已公开，请先在签发方撤销或轮换，再报告受影响的提交。删除文件无法撤销凭证。

报告涉及图片时，请注明所用的图片授权模式、手机模块版本和是否开启连续对话。绘图临时链接可通过当前 HTTPS 入口访问，请勿发送。网关兼容性问题只需说明接口格式和状态码，不提供真实请求头或服务地址。测试前可在 Mac 的「会话与活动」清空已有上下文，使用不含个人信息的色块图复现。

阿里云 DDNS 默认为关闭。检测出口、只读预检和同步通过物理网卡向 ipify 与 AWS 查询出口 IPv4，检测服务会看到该地址。DDNS 使用网卡对应的 IPv4 DNS 服务器。普通域名检查遇到虚拟地址或解析失败也会通过该 DNS 服务器查询你输入的域名。密钥只用于在 Mac 上签名阿里云请求。启用后请勿在其他网络运行更新器。若怀疑密钥泄露，在阿里云撤销并更换密钥，清除本机配置不能撤销云端密钥。

## 提交前检查

1. 用合成数据编写测试。把仅用于本机的输入放在已忽略的 `private/` 目录。
2. 运行 `git diff --cached`，逐项检查暂存内容。忽略规则无法保护已经跟踪的文件。
3. 确认 Git 提交邮箱适合公开。可使用 [GitHub 隐私邮箱](https://docs.github.com/en/account-and-profile/reference/email-addresses-reference)。

## Report privately

Keep installation URLs, domain names, public IPs, certificate private keys and ACME accounts private. Only the HTTPS listener should receive public traffic. The health check is public.

Use [GitHub private vulnerability reporting](https://github.com/Siriuser/SiriBridge/security/advisories/new) for possible data exposure, unauthorized access, or unexpected billing. Include the affected revision, expected and actual behavior, and a minimal reproduction with synthetic inputs.

Keep credentials, cookies, private keys, pairing codes, device IDs, private hostnames, raw logs, captures, and real photos out of commits, public discussions, and security reports. Revoke or rotate any exposed credential at its issuer before reporting the affected revision.

For photo-related issues, include the policy, module version and whether conversation memory was enabled. Use a synthetic image. Omit temporary media links, provider URLs, headers and gateway credentials.

Keep local-only fixtures under the ignored `private/` directory. Check `git diff --cached` and your commit email before publishing. Ignore rules do not protect files Git already tracks.
