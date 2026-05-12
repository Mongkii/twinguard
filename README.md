# TwinGuard

A guided CLI wizard that clones your Steam Guard Mobile Authenticator into bot-usable secrets — without breaking the authenticator on your phone.


https://github.com/user-attachments/assets/9bd017b3-65eb-466e-bd7c-2ccb2bb77451


If you want a Steam trading bot, market bot, or any account that logs in autonomously, you need the `shared_secret` and `identity_secret`. Steam generates those secrets exactly once, during initial Steam Guard setup, and never exposes them after that. The only way to extract them is to remove your current authenticator and add a new one through a script that captures the values before Steam hides them again.

TwinGuard does exactly that, with one important twist: **it stops the registration halfway through, so you can finalise on your phone.** Steam serves the same pending registration to your Steam Mobile app and to the script, which means both end up holding the same `shared_secret`. Your phone keeps generating Steam Guard codes normally, and your bot generates identical ones.

## Run it (no install, one command)

### macOS / Linux

```sh
curl -fsSL https://raw.githubusercontent.com/Jasperhino/twinguard/main/install.sh | sh
```

### Windows (PowerShell or Windows Terminal — not Git Bash)

```powershell
irm https://raw.githubusercontent.com/Jasperhino/twinguard/main/install.ps1 | iex
```

Each script auto-detects your OS and architecture, downloads the matching prebuilt binary from the latest GitHub Release into a temporary directory, and runs it. Nothing is installed system-wide and nothing is left behind after you reboot. No Rust toolchain, no Cargo, no Python.

If you'd rather grab the binary yourself, releases live at https://github.com/Jasperhino/twinguard/releases — pick the right one for your platform and run it.

### From source (if you have Cargo)

```sh
cargo install --git https://github.com/Jasperhino/twinguard.git
twinguard
```

## What you need before starting

- A Steam account.
- Your account's recovery code, **or** access to the Steam Mobile app currently set as the authenticator. You need this to remove the existing Steam Guard.
- An email account that can receive Steam's login confirmation codes.
- A phone that can receive SMS for the Steam Guard activation code.
- Acceptance that **removing your authenticator triggers a 15-day hold on trades and Market listings.** That is Valve's policy. TwinGuard cannot bypass it.

## What TwinGuard does, step by step

1. Explains the trade-hold caveat and confirms you want to proceed.
2. Confirms you have already removed your existing Steam Guard. (Valve does not expose an API for this — you have to do it via the Steam Mobile app or with your recovery code.)
3. Prompts for your Steam username and password.
4. Handles the email login code Steam sends to verify the new session.
5. Calls Steam's `AddAuthenticator` API — Steam generates the secrets and sends an SMS to your phone.
6. Displays `shared_secret`, `identity_secret`, `revocation_code`, and the otpauth URI on screen.
7. Writes them to `2FA-secrets.json` in the current directory.
8. **Stops there.** Tells you to open Steam Mobile → Add Authenticator → enter the SMS code there. That second SMS from Steam Mobile should contain the same code; if it does, Steam serves the same secrets to Steam Mobile and your phone finalises the registration.
9. Reminds you — loudly — to back up the `revocation_code` and delete `2FA-secrets.json` once stored somewhere safe.

## What TwinGuard does not do

- It does not store, transmit, or phone home with your secrets. Everything stays on your machine. Read [`src/main.rs`](src/main.rs) — it's about 200 lines.
- It does not remove your existing Steam Guard for you. Valve requires that to happen through the Steam Mobile app or the recovery-code flow.
- It does not bypass the 15-day trade hold. Nothing can.
- It does not call `FinalizeAddAuthenticator` itself — finalising in the script would leave your phone's Steam Mobile app without an authenticator. The whole point of TwinGuard is to let both finish in sync.

## Built on

- [`steamguard`](https://crates.io/crates/steamguard) — the Rust library behind [`steamguard-cli`](https://github.com/dyc3/steamguard-cli) (a port of Steam Desktop Authenticator). Does the actual Steam protocol work.
- [`dialoguer`](https://crates.io/crates/dialoguer) — interactive prompts.
- [`console`](https://crates.io/crates/console) — styled terminal output.
- [`reqwest`](https://crates.io/crates/reqwest) — HTTPS to Steam's API.

## Why not just use `steamguard-cli`?

`steamguard-cli setup` does run the same Steam API calls, but it calls `FinalizeAddAuthenticator` in the script. That works fine if you only care about the bot, but it leaves your phone without a working authenticator — the Steam Mobile app cannot import an existing maFile, so you can't put the secrets back. TwinGuard's deliberate decision to **not finalize in code** is the difference. Steam Mobile finalises on the phone using the same pending registration, both sides walk away with the same `shared_secret`, and everything keeps working.

## License

MIT.
