"""Step-by-step wizard flow.

Each step is a function that takes the rich Console (and any state it needs)
and either returns the next piece of state or raises to abort. Keeping the
steps as plain functions makes the flow easy to skim and reorder.
"""
from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import questionary
from rich.console import Console
from rich.panel import Panel
from rich.table import Table

from twinguard.steam_session import (
    ExistingGuardStillActive,
    SteamLoginError,
    begin_add_authenticator,
    finalize_authenticator,
    login,
)

SECRETS_FILENAME = "2FA-secrets.json"


def run_wizard(console: Console) -> None:
    _welcome(console)
    if not _confirm_trade_hold(console):
        console.print("[yellow]Aborted. Nothing changed.[/yellow]")
        return

    _explain_remove_old_guard(console)
    if not questionary.confirm(
        "Have you already removed your existing Steam Guard?",
        default=False,
    ).ask():
        console.print(
            "[yellow]Come back once your account has no active authenticator. "
            "TwinGuard cannot remove it for you.[/yellow]"
        )
        return

    username = questionary.text("Steam account name (login, not display name):").ask()
    if not username:
        return
    password = questionary.password("Password:").ask()
    if not password:
        return

    try:
        client = login(console, username=username, password=password)
    except ExistingGuardStillActive:
        console.print(
            "[red]Steam says this account still has an authenticator attached.[/red] "
            "Remove it first (Steam Mobile app or recovery code) and re-run TwinGuard."
        )
        return
    except SteamLoginError as exc:
        console.print(f"[red]Login failed:[/red] {exc}")
        return

    console.print("[green]Logged in.[/green] Asking Steam to issue new authenticator secrets...")
    authenticator = begin_add_authenticator(client)
    secrets: dict[str, Any] = dict(authenticator.secrets)

    _show_secrets(console, secrets)
    _save_secrets_file(console, secrets)

    sms_code = questionary.text(
        "Enter the SMS code Steam just sent to your phone:",
    ).ask()
    if not sms_code:
        console.print(
            "[yellow]No code entered. The authenticator is registered but unconfirmed — "
            "re-run TwinGuard and finalize before using the secrets.[/yellow]"
        )
        return

    try:
        finalize_authenticator(authenticator, sms_code.strip())
    except Exception as exc:
        console.print(f"[red]Finalization failed:[/red] {exc}")
        console.print(
            "Your secrets are saved but the authenticator is not yet active. "
            "Check the SMS code and re-run if needed."
        )
        return

    _success(console)


# ---------- individual steps ----------


def _welcome(console: Console) -> None:
    console.print(
        Panel.fit(
            "[bold cyan]TwinGuard[/bold cyan] — clone your Steam Guard authenticator "
            "into bot-usable secrets.\n\n"
            "We will walk you through removing your existing Steam Guard, "
            "logging in to your account, and capturing the [bold]shared_secret[/bold] "
            "and [bold]identity_secret[/bold] you need for a Steam bot.",
            title="Welcome",
            border_style="cyan",
        )
    )


def _confirm_trade_hold(console: Console) -> bool:
    console.print(
        Panel(
            "Removing your authenticator triggers a [bold]15-day hold[/bold] on all "
            "trades and Community Market listings. This is Valve's policy. "
            "TwinGuard cannot bypass it.\n\n"
            "If you have pending trades or listings, finish them first.",
            title="Read this carefully",
            border_style="yellow",
        )
    )
    return bool(
        questionary.confirm("Understood — proceed?", default=False).ask()
    )


def _explain_remove_old_guard(console: Console) -> None:
    console.print(
        Panel(
            "Steam does not expose an API to remove an authenticator, so this step "
            "is on you. Two options:\n\n"
            "  1. [bold]Steam Mobile app[/bold] → Steam Guard → Remove Authenticator.\n"
            "  2. Use your [bold]recovery code[/bold] at "
            "https://help.steampowered.com/wizard/HelpWithLoginInfo (pick "
            "\"I no longer have access to my mobile authenticator\").\n\n"
            "When you're done, your account should have no active 2FA.",
            title="Step 1 — Remove existing Steam Guard",
            border_style="blue",
        )
    )


def _show_secrets(console: Console, secrets: dict[str, Any]) -> None:
    table = Table(title="Steam Guard secrets", show_lines=True, border_style="green")
    table.add_column("Key", style="bold")
    table.add_column("Value", style="white")
    for key in ("shared_secret", "identity_secret", "revocation_code"):
        if key in secrets:
            table.add_row(key, str(secrets[key]))
    console.print(table)
    console.print(
        "[bold red]Save the revocation_code somewhere safe right now.[/bold red] "
        "Without it you may lose access to your account."
    )


def _save_secrets_file(console: Console, secrets: dict[str, Any]) -> None:
    path = Path.cwd() / SECRETS_FILENAME
    path.write_text(json.dumps(secrets, indent=2, default=str), encoding="utf-8")
    console.print(f"Wrote [bold]{path}[/bold] — [red]delete this file[/red] once you've stored the secrets.")


def _success(console: Console) -> None:
    console.print(
        Panel.fit(
            "[bold green]Done.[/bold green] Your new Steam Guard authenticator is active "
            "and the secrets are in your hands. Plug them into your bot and you're set.\n\n"
            "Reminders:\n"
            "  • Back up the [bold]revocation_code[/bold].\n"
            f"  • Delete [bold]{SECRETS_FILENAME}[/bold] from this directory.\n"
            "  • Trades and Market listings are held for 15 days.",
            title="All set",
            border_style="green",
        )
    )
