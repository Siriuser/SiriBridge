# SiriBridge

[简体中文](README.md) · English

SiriBridge is a personal Tauri 2 app for macOS. It connects the Qwen extension in Siri on your iPhone to your authorized ChatGPT plan through a private Mac. Inference runs at OpenAI. No local model, API key, NAS, public host or router port forwarding is required.

**v0.1.4 preview.** Start with non-sensitive text. Your iPhone must already support and use the Qwen extension. Changes to iOS, Qwen or Shadowrocket may break the integration. SiriBridge cannot enable unavailable Apple Intelligence features.

## Try it

1. Run the Mac app, select **Continue with ChatGPT** and grant plan usage in your browser. Choose a model and select **验证订阅** to send a short, metered test.
2. Keep the Mac awake. Use [Tailscale Serve](https://tailscale.com/docs/reference/tailscale-cli/serve) to route private HTTPS traffic to `127.0.0.1:17841`. Use a non-identifying machine name before issuing a certificate. Certificates publish the DNS name in public transparency logs. Limit access to your own device. Keep Funnel off.
3. In **iPhone 接入**, check the private HTTPS origin. Use Shadowrocket's built-in Tailscale, import the module from this Mac, and check the scope of HTTPS decryption. The first request initiates pairing. Compare the six digits on both devices, approve on the Mac, then ask again. Check the last successful request timestamp on the Mac. See the [step-by-step guide in Chinese](docs/SETUP.md).
4. Closing the window keeps the service running in the menu bar. Quitting stops it. Verify your plan again after relaunching. Switching accounts clears pairing.

## Checking a paired phone

With v0.1.3, select **仅测连接** on the Mac before testing. While enabled, mobile requests stop at the Mac without invoking a model. Updated scripts avoid sending the question to the Mac in this mode. Older scripts can still send the question to your Mac. A spoken phrase alone cannot guarantee a free test. Choose **关闭仅测连接** when you want to resume model calls.

## Scope and risks

- One phone and one active account. Single-turn text, experimental writing and one inline JPEG, PNG or WebP. An image first travels to the Mac. Sending it to OpenAI requires a compatible model and separate approval on the Mac for each request. Image generation and follow-ups that depend on the previous photo are unsupported.
- The script adds only `prod-yabuli.qianwen.com` to HTTPS decryption and matches specific response paths. Trusting a local root CA has system-wide implications. Review all enabled modules. Unmatched, oversize or unhandled requests may still reach Qwen.
- The login credentials and a hash of the device secret are in macOS Keychain. Shadowrocket stores the original device credential. Only use trusted scripts. Keep credentials, local configuration, personal hostnames and captures out of this repository.
- The app does not intentionally log conversations. OpenAI receives authorized inputs. Only the app owner's plan is supported. There is no paid API fallback. Review any extra credit settings in ChatGPT. See the [terms](https://openai.com/policies/sign-in-with-chatgpt-terms/) and [preview limitations](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations).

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
