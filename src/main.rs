use anyhow::{anyhow, Context, Result};
use console::{style, Term};
use dialoguer::{theme::ColorfulTheme, Confirm, Input, Password};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use steamguard::{
    protobufs::steammessages_auth_steamclient::{
        EAuthSessionGuardType, EAuthTokenPlatformType,
    },
    transport::WebApiTransport,
    AccountLinker, DeviceDetails, ExposeSecret, UserLogin,
};

const SECRETS_FILENAME: &str = "2FA-secrets.json";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("\n{} {:#}", style("error:").red().bold(), err);
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let term = Term::stdout();
    let theme = ColorfulTheme::default();

    welcome(&term)?;

    if !confirm_trade_hold(&theme)? {
        term.write_line(&format!("{}", style("Aborted. Nothing changed.").yellow()))?;
        return Ok(());
    }

    explain_remove_old_guard(&term)?;

    if !Confirm::with_theme(&theme)
        .with_prompt("Have you already removed your existing Steam Guard?")
        .default(false)
        .interact()?
    {
        term.write_line(
            &format!("{}", style(
                "Come back once your account has no active authenticator. TwinGuard cannot remove it for you.",
            ).yellow()),
        )?;
        return Ok(());
    }

    let username: String = Input::with_theme(&theme)
        .with_prompt("Steam account name (login, not display name)")
        .interact_text()?;

    let password: String = Password::with_theme(&theme)
        .with_prompt("Password")
        .interact()?;

    let http = reqwest::blocking::Client::new();
    let transport = WebApiTransport::new(http);

    let device = DeviceDetails {
        friendly_name: "TwinGuard wizard".to_string(),
        platform_type: EAuthTokenPlatformType::k_EAuthTokenPlatformType_MobileApp,
        os_type: -600,
        gaming_device_type: 528,
    };

    let mut steam = UserLogin::new(transport.clone(), device);

    let _allowed = steam
        .begin_auth_via_credentials(&username, &password)
        .map_err(|e| anyhow!("login rejected by Steam: {e:?}"))?;

    let email_code: String = Input::with_theme(&theme)
        .with_prompt("Email 2FA code")
        .interact_text()?;

    steam
        .submit_steam_guard_code(
            EAuthSessionGuardType::k_EAuthSessionGuardType_EmailCode,
            email_code,
        )
        .map_err(|e| anyhow!("email code rejected: {e:?}"))?;

    term.write_line(&format!(
        "{} Waiting for Steam to confirm the new session...",
        style(">").cyan().bold()
    ))?;

    let tokens = steam
        .poll_until_tokens()
        .map_err(|e| anyhow!("polling for auth tokens failed: {e:?}"))?;

    term.write_line(&format!(
        "{} Asking Steam to issue new authenticator secrets...",
        style(">").cyan().bold()
    ))?;

    let mut linker = AccountLinker::new(transport, tokens);
    let link_info = linker
        .link()
        .map_err(|e| anyhow!("AddAuthenticator failed: {e:?}"))?;

    let account = link_info.into_account();

    show_secrets(&term, &account)?;
    save_secrets(&account)?;
    finish_on_phone(&term)?;

    Ok(())
}

fn welcome(term: &Term) -> Result<()> {
    term.write_line("")?;
    term.write_line(&format!(
        "{}",
        style("┌─ TwinGuard ─────────────────────────────────────────────────┐").cyan(),
    ))?;
    term.write_line(&format!(
        "{} clone your Steam Guard authenticator into bot-usable secrets. {}",
        style("│").cyan(),
        style("│").cyan(),
    ))?;
    term.write_line(&format!(
        "{}",
        style("└─────────────────────────────────────────────────────────────┘").cyan(),
    ))?;
    term.write_line("")?;
    Ok(())
}

fn confirm_trade_hold(theme: &ColorfulTheme) -> Result<bool> {
    println!(
        "{}",
        style(
            "Removing your authenticator triggers a 15-day hold on trades and Market listings.\n\
             This is Valve's policy — TwinGuard cannot bypass it.",
        )
        .yellow()
    );
    Confirm::with_theme(theme)
        .with_prompt("Understood — proceed?")
        .default(false)
        .interact()
        .context("reading confirmation")
}

fn explain_remove_old_guard(term: &Term) -> Result<()> {
    term.write_line("")?;
    term.write_line(&format!(
        "{}",
        style("Step 1 — Remove existing Steam Guard").blue().bold()
    ))?;
    term.write_line(
        "Steam does not expose an API to remove an authenticator. Two options:",
    )?;
    term.write_line(
        "  1. Steam Mobile app → Steam Guard → Remove Authenticator.",
    )?;
    term.write_line(
        "  2. Use your recovery code at https://help.steampowered.com/wizard/HelpWithLoginInfo",
    )?;
    term.write_line("")?;
    Ok(())
}

fn show_secrets(term: &Term, account: &steamguard::SteamGuardAccount) -> Result<()> {
    term.write_line("")?;
    term.write_line(&format!(
        "{}",
        style("Steam Guard secrets — save these now").green().bold()
    ))?;
    term.write_line(&format!(
        "  shared_secret    : {}",
        account.secret_1.expose_secret()
    ))?;
    term.write_line(&format!(
        "  identity_secret  : {}",
        account.identity_secret.expose_secret()
    ))?;
    term.write_line(&format!(
        "  revocation_code  : {}",
        account.revocation_code.expose_secret()
    ))?;
    term.write_line(&format!(
        "  uri              : {}",
        account.uri.expose_secret()
    ))?;
    term.write_line("")?;
    term.write_line(&format!(
        "{} {}",
        style("!").red().bold(),
        style("Back up the revocation_code right now — without it you may lose account access.")
            .red()
    ))?;
    Ok(())
}

fn save_secrets(account: &steamguard::SteamGuardAccount) -> Result<()> {
    let payload = json!({
        "shared_secret": account.secret_1.expose_secret(),
        "identity_secret": account.identity_secret.expose_secret(),
        "revocation_code": account.revocation_code.expose_secret(),
        "uri": account.uri.expose_secret(),
        "account_name": account.account_name,
        "steam_id": account.steam_id,
        "serial_number": account.serial_number,
        "token_gid": account.token_gid,
        "device_id": account.device_id,
    });

    let path = PathBuf::from(SECRETS_FILENAME);
    fs::write(&path, serde_json::to_string_pretty(&payload)?)
        .with_context(|| format!("writing {}", path.display()))?;
    println!(
        "Wrote {} — delete this file once you've stored the secrets.",
        style(path.display()).bold()
    );
    Ok(())
}

fn finish_on_phone(term: &Term) -> Result<()> {
    term.write_line("")?;
    term.write_line(&format!(
        "{}",
        style("Last step — finish on your phone").blue().bold()
    ))?;
    term.write_line("Steam just sent an SMS to your phone with a confirmation code.")?;
    term.write_line("")?;
    term.write_line("  1. Open the Steam Mobile app.")?;
    term.write_line("  2. Steam Guard → Add Authenticator.")?;
    term.write_line("  3. Steam will send a SECOND SMS — it must contain the SAME code.")?;
    term.write_line(
        "     If the codes differ, the registration timed out. Re-run TwinGuard.",
    )?;
    term.write_line("  4. Enter the code in Steam Mobile to finalise.")?;
    term.write_line("")?;
    term.write_line(&format!(
        "{} Doing it on the phone (not in this script) is what keeps Steam Mobile",
        style("Why?").dim()
    ))?;
    term.write_line(&format!(
        "{} working as your authenticator. Both the phone and your saved secrets",
        style("    ").dim()
    ))?;
    term.write_line(&format!(
        "{} will end up sharing the same shared_secret.",
        style("    ").dim()
    ))?;
    term.write_line("")?;
    term.write_line(&format!(
        "{} {}",
        style("✓").green().bold(),
        style("Once the phone is done you're set. Bot + phone will generate identical codes.")
            .green()
            .bold()
    ))?;
    term.write_line("Reminders:")?;
    term.write_line("  • Back up the revocation_code shown above.")?;
    term.write_line(&format!(
        "  • Delete {} from this directory once stored safely.",
        SECRETS_FILENAME
    ))?;
    term.write_line("  • Trades and Market listings are held for 15 days.")?;
    Ok(())
}
