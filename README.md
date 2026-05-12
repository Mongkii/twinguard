# TwinGuard

A guided CLI wizard that clones your Steam Guard Mobile Authenticator into bot-usable secrets (`shared_secret`, `identity_secret`).

If you want a Steam trading bot, market bot, or any account that logs in autonomously, you need these secrets. Steam only generates them once — during initial Steam Guard setup — so the only way to extract them is to remove your current authenticator and add a new one through a script that captures the values.

TwinGuard walks you through that process step by step, including the parts that suck (the 15-day trade hold, the SMS dance, the captcha-handling).

## Install & run

```bash
uvx twinguard
```

Or, if you prefer `pipx`:

```bash
pipx run twinguard
```

That's it. No clone, no venv, no pip install. The wizard takes it from there.

> **Windows users:** run TwinGuard from **cmd.exe**, **PowerShell**, or **Windows Terminal**. Git Bash / MinTTY / Cygwin terminals don't expose a real Windows console, which the interactive prompts require.

## What you need before starting

- A Steam account.
- Your account's recovery code, **or** access to the Steam Mobile app on a phone you currently use as the authenticator. You need this to remove the existing Steam Guard.
- An email account that can receive Steam's confirmation codes.
- A phone that can receive SMS for the Steam Guard activation code.
- Acceptance that **removing your authenticator triggers a 15-day hold on trades and Market listings.** That is Valve's policy. TwinGuard cannot bypass it.

## What TwinGuard does

1. Explains the trade-hold caveat and confirms you want to proceed.
2. Guides you through removing your existing Steam Guard (this part must be done by you in the Steam Mobile app or with your recovery code — Valve does not expose an API for it).
3. Logs into your Steam account from the script (handling email codes / captchas as they come up).
4. Calls Steam's "add authenticator" API and captures `shared_secret`, `identity_secret`, and `revocation_code`.
5. Waits for the SMS confirmation code from Steam.
6. Finalises the new authenticator.
7. Shows you the secrets and writes them to `2FA-secrets.json` in the current directory.
8. Reminds you — loudly — to back up the `revocation_code` and delete `2FA-secrets.json` once you've stored it somewhere safe.

## What TwinGuard does not do

- It does not store, transmit, or phone home with your secrets. Everything stays on your machine.
- It does not remove your existing Steam Guard for you. Valve requires that to happen through the Steam Mobile app or the recovery-code flow.
- It does not bypass the 15-day trade hold. Nothing can.

## Built on

- [`ValvePython/steam`](https://github.com/ValvePython/steam) — the actual Steam API client doing the heavy lifting.
- [`questionary`](https://github.com/tmbo/questionary) — interactive prompts.
- [`rich`](https://github.com/Textualize/rich) — styled terminal output.

## License

MIT.
