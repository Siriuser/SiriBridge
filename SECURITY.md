# 安全报告 · Security policy

## 私下报告

发现可能泄露内容、绕过设备授权或意外产生费用的问题时，请使用 [GitHub 私密漏洞报告](https://github.com/Siriuser/SiriBridge/security/advisories/new)。请附上提交版本、预期行为、实际行为和使用虚构数据的最小复现步骤。

请勿把令牌、Cookie、私钥、配对二维码、设备标识、私人域名、原始日志、抓包或真实照片提交到仓库、公开讨论区或漏洞报告。若凭证已公开，请先在签发方撤销或轮换，再报告受影响的提交。删除文件无法撤销凭证。

## 提交前检查

1. 用合成数据编写测试。把仅用于本机的输入放在已忽略的 `private/` 目录。
2. 运行 `git diff --cached`，逐项检查暂存内容。忽略规则无法保护已经跟踪的文件。
3. 确认 Git 提交邮箱适合公开。可使用 [GitHub 隐私邮箱](https://docs.github.com/en/account-and-profile/reference/email-addresses-reference)。

## Report privately

Use [GitHub private vulnerability reporting](https://github.com/Siriuser/SiriBridge/security/advisories/new) for possible data exposure, unauthorized access, or unexpected billing. Include the affected revision, expected and actual behavior, and a minimal reproduction with synthetic inputs.

Keep credentials, cookies, private keys, pairing codes, device IDs, private hostnames, raw logs, captures, and real photos out of commits, public discussions, and security reports. Revoke or rotate any exposed credential at its issuer before reporting the affected revision.

Keep local-only fixtures under the ignored `private/` directory. Check `git diff --cached` and your commit email before publishing. Ignore rules do not protect files Git already tracks.
