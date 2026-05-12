"""Thin wrapper around ValvePython/steam for the bits TwinGuard needs.

Keeps the wizard module free of Steam-specific concepts (EResult codes,
SteamAuthenticator construction, etc.) so the flow reads top-to-bottom.
"""
from __future__ import annotations

from typing import Any

import questionary
from rich.console import Console

from steam.client import SteamClient
from steam.enums.common import EResult
from steam.guard import SteamAuthenticator

CAPTCHA_URL_TEMPLATE = "https://steamcommunity.com/login/rendercaptcha/?gid={gid}"


class SteamLoginError(RuntimeError):
    """Login could not complete — bad credentials, rate-limited, network, etc."""


class ExistingGuardStillActive(RuntimeError):
    """The account still has an authenticator attached; user must remove it first."""


def login(console: Console, *, username: str, password: str) -> SteamClient:
    """Log in to Steam, handling email-code and captcha challenges interactively.

    Refuses to proceed if the account still has an active authenticator —
    TwinGuard's whole purpose is to set up a fresh one.
    """
    client = SteamClient()
    auth_code: str | None = None
    captcha_text: str | None = None
    captcha_gid: int = -1

    for _ in range(5):
        result = client.login(
            username=username,
            password=password,
            auth_code=auth_code,
            captcha=captcha_text,
        )

        if result == EResult.OK:
            return client

        if result == EResult.AccountLoginDeniedNeedTwoFactor:
            raise ExistingGuardStillActive()

        if result == EResult.AccountLogonDenied:
            console.print(
                "[cyan]Steam sent an email confirmation code to the address on file.[/cyan]"
            )
            auth_code = questionary.text("Email code:").ask()
            if not auth_code:
                raise SteamLoginError("No email code entered.")
            continue

        if result == EResult.InvalidLoginAuthCode:
            console.print("[red]That email code didn't match. Try again.[/red]")
            auth_code = questionary.text("Email code:").ask()
            if not auth_code:
                raise SteamLoginError("No email code entered.")
            continue

        if result == EResult.AccountLoginDeniedNeedCaptcha:
            captcha_gid = client.captcha_gid
            url = CAPTCHA_URL_TEMPLATE.format(gid=captcha_gid)
            console.print(f"[cyan]Steam wants a captcha solved:[/cyan] {url}")
            captcha_text = questionary.text("Captcha text:").ask()
            if not captcha_text:
                raise SteamLoginError("No captcha text entered.")
            continue

        if result == EResult.InvalidPassword:
            raise SteamLoginError("Invalid password.")

        if result == EResult.RateLimitExceeded:
            raise SteamLoginError(
                "Steam rate-limited this login. Wait a few minutes and try again."
            )

        raise SteamLoginError(f"Unexpected login result: {result!r}")

    raise SteamLoginError("Too many login attempts.")


def begin_add_authenticator(client: SteamClient) -> SteamAuthenticator:
    """Register a fresh authenticator with Steam.

    On success, `authenticator.secrets` contains shared_secret, identity_secret,
    and revocation_code. Steam also sends an SMS to the account's registered phone
    that must be passed to `finalize_authenticator` to confirm the registration.
    """
    authenticator = SteamAuthenticator(backend=client)
    authenticator.add()
    return authenticator


def finalize_authenticator(authenticator: SteamAuthenticator, sms_code: str) -> dict[str, Any]:
    """Confirm the SMS code Steam sent during `begin_add_authenticator`."""
    authenticator.finalize(sms_code)
    return dict(authenticator.secrets)
