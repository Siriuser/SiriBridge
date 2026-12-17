# SiriBridge

[简体中文](README.md) · English

SiriBridge is a personal Tauri 2 app for macOS. It connects the Qwen extension in Siri on your iPhone to your authorized ChatGPT plan through a private Mac. The Mac manages routing and conversation context. Inference runs in the cloud. Use either direct HTTPS or a Tailscale network. Neither requires a NAS or a local model.

**v0.5.1 preview** · [Direct HTTPS (Chinese)](docs/DIRECT.md) · [Setup and upgrade (Chinese)](docs/SETUP.md) · [Server settings (Chinese)](docs/SERVER.md) · [Phone script](modules/shadowrocket/request.js)

> **Upgrade notice**　This version automatically forwards photos submitted by your paired phone to the selected model. Before using the phone, choose a different policy in **服务策略** if you want to approve photos individually or block them. Switching to a new hostname requires a one-time pairing with its own 0.3.0 module.

**Direct HTTPS** uses your existing domain. Forward public TCP 443 to port 8443 on the Mac. SiriBridge handles certificates and renewal with Let’s Encrypt TLS-ALPN-01. By default, your existing DDNS updater manages DNS. Direct HTTPS needs only the hostname. Optionally enable AliDNS updates on a stationary Mac to manage an existing A record, including one reached through a same-zone CNAME. Use **检测出口** to check the public IPv4 with ipify and AWS Check IP without cloud credentials. On macOS the DDNS client binds DNS queries, both probes and AliDNS requests to the active Ethernet or Wi-Fi interface. If binding fails, the updater skips the check. ChatGPT continues to use the existing proxy and routing settings. Confirm the home WAN address before enabling. The updater checks about every five minutes, survives app restarts and can be paused separately from HTTPS. See the [deployment guide](docs/DIRECT.md).

## Try it

1. Select **Continue with ChatGPT** and grant plan usage in your browser. Choose an image-capable model and select **验证订阅** to send a short, metered test.
2. Keep your Mac awake, signed in and online. Choose direct HTTPS in **iPhone 接入** or use [Tailscale Serve](https://tailscale.com/docs/reference/tailscale-cli/serve) to forward private HTTPS to `127.0.0.1:17841`. Pick a non-identifying machine name first. Certificate transparency logs publish DNS names. Limit access to your devices and keep Funnel off.
3. In **iPhone 接入**, test the selected origin. Scan the 30-request connectivity test with Safari. Only the private option needs Shadowrocket’s built-in Tailscale. Import the module from your Mac and check the scope of HTTPS decryption. Compare the six digits from the first request and approve pairing once on the Mac.
4. Ask a question or point Visual Intelligence at a non-sensitive test card. Wait for a reply before asking a follow-up in the same conversation. Check the turn number on the Mac in **会话与活动**.
5. Closing the window keeps the service in the menu bar. Quitting clears all conversations and stops the listener. Preferences and the last successful verification for the same model and account survive a restart.

## Features and data flow

- One paired phone per origin, one active transport. Separate switches and prompts for Siri Q&A, writing assistance and visual questions. Search with citations is optional and depends on provider support. Select **仅测连接** to stop mobile model calls during connectivity checks.
- The default policy accepts a single inline JPEG, PNG or WebP automatically. Mac confirmation, automatic one-shot use and text-only mode are alternatives. History stays in memory for 60 idle minutes. The original photo expires 2 minutes after approval, even if you keep asking questions. Configure either value once or set it to 0 to disable its timer. Context is bounded to six conversations with up to twelve exchanges each.
- Follow-ups may send earlier text and the authorized image to the provider again, using additional quota. After photo expiry only the text remains. The app keeps activity metadata in memory and lets you clear it with the history.
- Optional HTTPS gateways support multiple API formats and separate drawing and editing models. External calls and drawing start disabled. Failure never triggers a paid API fallback. Gateway credentials stay separate from subscription access. See the [terms](https://openai.com/policies/sign-in-with-chatgpt-terms/) and [preview limitations](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations).
- The phone needs a working Qwen extension and Shadowrocket. The module adds only `prod-yabuli.qianwen.com` to HTTPS decryption. Trusting a root CA has system-wide implications. Requests outside the script's scope, over its size limit or disabled in the Mac settings may reach Qwen. The protocol can change with iOS updates.
- Login credentials, settings, gateway keys, optional AliDNS credentials, direct HTTPS keys and a hash of the phone secret live in macOS Keychain. The device secret lives in Shadowrocket's script storage. Keep personal data, credentials, hostnames and captures out of this repository.

## Build and check

Use macOS 13+, Xcode Command Line Tools, recent stable Rust with rustfmt and Clippy, and Node.js 22.12+.

```sh
npm ci --prefix apps/desktop
cargo fetch --locked --target "$(rustc -vV | awk '/^host:/ {print $2}')"
./scripts/check.sh
npm --prefix apps/desktop run tauri -- dev
```

Tests use synthetic data and temporary loopback listeners. They require no ChatGPT account. To build a universal local app without Developer ID signing or notarization, run the following from the repository root.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
RUSTFLAGS="--remap-path-prefix=$HOME=/build" npm --prefix apps/desktop run tauri -- build --target universal-apple-darwin --bundles app --no-sign
```

Please report security concerns [privately](SECURITY.md). [MIT License](LICENSE). Response helpers adapted from [siri-llm](https://github.com/SirilLM/siri-llm) under its [MIT license](modules/shadowrocket/THIRD_PARTY_LICENSE.txt). Independent project unaffiliated with Apple, OpenAI, Tailscale, Shadowrocket or the upstream project.
