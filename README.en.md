# SiriBridge

[简体中文](README.md) · English

SiriBridge is an open-source macOS companion for Siri. The goal is to ask a question from your own iPhone and use your Mac to choose a model, decide whether to send images, and control how the request is billed.

**Early development.** The repository contains an offline [Rust policy library](crates/policy/src/lib.rs) and tests. The desktop app, device pairing, and live model connections are still on the roadmap. There is no installer yet.

## One photo, two questions

You ask Siri to translate a photo of a menu. Then you ask which dishes contain peanuts. The follow-up is text only, but the conversation history could send the photo again.

SiriBridge checks for image approval based on the **whole outgoing request**, including attachments in earlier turns. The design also stops a request when the plan limit is reached. Switching to paid API access or another provider requires a separate choice.

## Run the checks

Use a stable Rust toolchain with Rust 2024 Edition support. From the repository root, run the following command. The tests use synthetic inputs and need no network, accounts, API keys, or certificates.

```sh
cargo test --workspace --frozen
```

Before submitting changes, run [`./scripts/check.sh`](scripts/check.sh) to check formatting, run Clippy, and execute the tests. Install the rustfmt and Clippy components first.

The library checks facts supplied by the host. A future integration must verify device identity, obtain consent, and inspect the full payload before calling it. Client-provided assertions alone cannot establish authorization.

## Roadmap

| Component | Goal | Status |
| --- | --- | --- |
| Rust policy | Check plan consent, image approval, and model support | Offline tests available |
| Mac app | Tauri 2 menu bar, connection status, device revocation, and Keychain storage | Planned |
| iPhone pairing | Submit specific tasks over a private connection and test with synthetic fixtures | Planned |
| ChatGPT connection | Use official sign-in on the Mac and verify text and image requests separately | Planned |

The planned subscription integration is limited to the authenticated user's own tasks within SiriBridge. Account sharing and general-purpose API access are out of scope. See the [OpenAI terms](https://openai.com/policies/sign-in-with-chatgpt-terms/) and [feature limits](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations). Cloud providers receive content you authorize for their models.

## Contributing

Use Issues for feature discussions and include tests with pull requests. Reproduce problems with synthetic data. See [SECURITY.md](SECURITY.md) for private reporting and guidance on handling sensitive information.

Inspired by [siri-llm](https://github.com/SirilLM/siri-llm). SiriBridge is an independent project unaffiliated with Apple, OpenAI, or the upstream project. Released under the [MIT License](LICENSE).
