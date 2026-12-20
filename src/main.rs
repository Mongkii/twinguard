use anyhow::{bail, ensure, Result};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::{
    io::{self, IsTerminal, Write},
    process::ExitCode,
    sync::mpsc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use steamguard::{
    accountlinker::AccountLinkConfirmType,
    protobufs::{
        enums::ESessionPersistence::{
            self, k_ESessionPersistence_Ephemeral as Ephemeral,
            k_ESessionPersistence_Persistent as Persistent,
        },
        service_twofactor::{CTwoFactor_AddAuthenticator_Request, CTwoFactor_Status_Request},
        steammessages_auth_steamclient::{EAuthSessionGuardType::*, EAuthTokenPlatformType},
    },
    steamapi::{get_server_time, EResult, TwoFactorClient},
    token::{Tokens, TwoFactorSecret},
    transport::{TransportError, WebApiTransport},
    DeviceDetails, LoginError, UserLogin,
};
use zeroize::Zeroizing;

type Client = TwoFactorClient<WebApiTransport>;

extern "C" {
    fn display_qr(bytes: *const u8, len: usize, demo: i32) -> i32;
}

fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|_| {
        eprintln!("内部错误，已停止。请在 iPhone 核实令牌状态。")
    }));
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("已停止 · {e}");
            ExitCode::FAILURE
        }
    }
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn prompt(label: &str) -> Result<String> {
    print!("{label} ");
    io::stdout().flush()?;
    let mut line = String::new();
    ensure!(io::stdin().read_line(&mut line)? > 0, "终端已关闭");
    Ok(line.trim().to_owned())
}

fn hidden(label: &str) -> Result<Zeroizing<String>> {
    let value = Zeroizing::new(rpassword::prompt_password(label)?);
    ensure!(!value.is_empty(), "已取消");
    Ok(value)
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mode = match args.as_slice() {
        [] => "setup",
        [arg] if arg == "--demo" => "demo",
        [arg] if arg == "--check" => "check",
        [arg] if arg == "--help" => {
            println!("TwinGuard 0.2 · macOS\n--demo   离线测试 1Password 扫码\n--check  仅检查 Steam 连接与时钟\n无参数   交互登记一个账号。请勿在命令行附带凭据。");
            return Ok(());
        }
        _ => bail!("参数无效。使用 --help 查看用法，请勿传入账号或凭据"),
    };

    if mode != "check" {
        ensure!(
            io::stdin().is_terminal() && io::stdout().is_terminal() && io::stderr().is_terminal(),
            "请在本机交互式终端运行，禁止重定向"
        );
        ensure!(
            std::env::var_os("SSH_CONNECTION").is_none(),
            "请直接在 Mac 上运行"
        );
        let limits = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // This affects only the current process
        ensure!(
            unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limits) } == 0,
            "无法关闭进程内存转储"
        );
    }
    if mode == "demo" {
        let seed = *b"12345678901234567890";
        let key = TwoFactorSecret::from_bytes(seed.to_vec());
        let uri = otp_uri("TwinGuard-DEMO", &seed);
        loop {
            let time = now()?;
            println!(
                "公开演练数据 · 当前 {}（余 {} 秒），下一组 {}。不要用于真实账号。",
                key.generate_code(time),
                30 - time % 30,
                key.generate_code(time + 30)
            );
            show(&uri, true)?;
            let after = now()?;
            println!(
                "演练 · 此刻 {}（余 {} 秒），下一组 {}。请核对 1Password。",
                key.generate_code(after),
                30 - after % 30,
                key.generate_code(after + 30)
            );
            if prompt("输入 r 刷新演练，直接回车结束。")? != "r" {
                return Ok(());
            }
        }
    }

    println!("正在检查 Steam 连接与时钟…");
    let http = reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| anyhow::anyhow!("无法初始化 HTTPS"))?;
    let transport = WebApiTransport::new(http);
    let clock = get_server_time(transport.clone())
        .map_err(|_| anyhow::anyhow!("Steam 时间服务不可用，请先检查网络，暂勿移除令牌"))?;
    ensure!(
        clock.server_time().abs_diff(now()?) <= 8,
        "Mac 时间与 Steam 偏差过大，请开启自动设置时间"
    );
    println!("Steam 时间检查通过。");
    if mode == "check" {
        return Ok(());
    }
    println!("每次仅登记一个账号。请先完成 --demo。停止录屏、共享屏幕和终端记录。");
    println!("本工具不会移除令牌。若已有令牌，移除会导致 15 天交易和市场限制。共存无官方保证。");
    println!("请先确认 iPhone、绑定邮箱和手机号可用，已备份恢复码。仅在准备好时，在 iPhone 移除本次账号的旧令牌。");
    if prompt("当前账号已无移动令牌，输入 START 登录，回车退出。")? != "START"
    {
        return Ok(());
    }

    let name = prompt("Steam 登录名（非昵称）")?;
    ensure!(
        !name.is_empty() && name.len() <= 128 && name.bytes().all(|c| c.is_ascii_graphic()),
        "无效登录名"
    );
    println!("本次先请求非持久化会话（Ephemeral）。");
    let result = attempt(transport.clone(), &name, Ephemeral);
    let Err(ref error) = result else {
        return result;
    };
    if !error.is::<SessionDenied>() {
        return result;
    }
    eprintln!("{error}。仅凭这次拒绝无法判定是会话类型还是账号权限导致。");
    println!("可改用持久化会话重新登录一次。若已收到激活消息，请退出并先检查手机。");
    println!("持久化授权可能在退出后保留。操作结束或中断后，请单独撤销 TwinGuard Mac 的授权。");
    if prompt("输入 PERSIST 同意重试，直接回车退出。")? != "PERSIST" {
        bail!("未切换持久化会话");
    }
    let retry = attempt(transport, &name, Persistent);
    eprintln!("持久化登录提醒 · 请在 Steam → Steam Guard → 授权设备中核对登录时间，只登出本次 TwinGuard Mac，保留 iPhone。");
    retry
}

#[derive(Debug)]
struct SessionDenied(&'static str);

impl std::fmt::Display for SessionDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Steam 在{}时拒绝了当前会话的访问权限", self.0)
    }
}

impl std::error::Error for SessionDenied {}

fn denied(code: EResult) -> bool {
    matches!(code, EResult::AccessDenied | EResult::InsufficientPrivilege)
}

fn attempt(transport: WebApiTransport, name: &str, mode: ESessionPersistence) -> Result<()> {
    let tokens = login(transport.clone(), name, mode)?;
    let client = Client::new(transport);
    let steam_id = tokens
        .access_token()
        .decode()
        .ok()
        .and_then(|data| data.sub.parse::<u64>().ok())
        .filter(|id| *id > 0)
        .ok_or_else(|| anyhow::anyhow!("无法核实登录身份"))?;
    let status = query(&client, &tokens, steam_id)?;
    ensure!(
        status.has_state() && status.state() == 0,
        "当前存在移动令牌或状态不明确，未发起登记"
    );
    ensure!(
        !status.has_authenticator_allowed() || status.authenticator_allowed(),
        "Steam 暂不允许添加令牌"
    );
    println!("目标账号 {name} · SteamID {steam_id}。请核对 iPhone 当前账号。");
    if prompt("重新输入登录名以请求一次新令牌，回车取消。")? != name {
        return Ok(());
    }
    let result = enroll(&client, &tokens, steam_id, name, mode);
    if result.as_ref().is_err_and(|err| !err.is::<SessionDenied>()) {
        eprintln!(
            "登记可能已在 Steam 生效。先在 iPhone 核实状态并保存恢复码，请勿重复移除或重试登记。"
        );
    }
    result
}

fn login_error(e: LoginError) -> anyhow::Error {
    match e {
        LoginError::BadCredentials => anyhow::anyhow!("Steam 拒绝了账号或密码"),
        LoginError::TooManyAttempts => anyhow::anyhow!("Steam 已限流，请稍后再试"),
        LoginError::UnknownEResult(code) if denied(code) => SessionDenied("登录").into(),
        _ => anyhow::anyhow!("Steam 登录请求失败，检查网络和账号状态"),
    }
}

fn login(transport: WebApiTransport, name: &str, mode: ESessionPersistence) -> Result<Tokens> {
    let mut login = UserLogin::new(
        transport,
        DeviceDetails {
            friendly_name: "TwinGuard Mac".to_owned(),
            platform_type: EAuthTokenPlatformType::k_EAuthTokenPlatformType_MobileApp,
            os_type: -600,
            gaming_device_type: 528,
        },
    );
    let password = hidden("Steam 密码（隐藏输入） ")?;
    let response = login.begin_auth_via_credentials(name, &password, mode);
    drop(password);
    let methods = response.map_err(login_error)?;
    let allows = |kind| methods.iter().any(|m| m.confirmation_type == kind);
    let code_method = if allows(k_EAuthSessionGuardType_EmailCode) {
        Some((
            k_EAuthSessionGuardType_EmailCode,
            "Steam 邮件中的登录码（非激活码） ",
        ))
    } else if allows(k_EAuthSessionGuardType_DeviceCode) {
        Some((
            k_EAuthSessionGuardType_DeviceCode,
            "Steam App 的五位登录码 ",
        ))
    } else if allows(k_EAuthSessionGuardType_DeviceConfirmation) {
        println!("请在 Steam App 核实并批准本次登录。");
        None
    } else if allows(k_EAuthSessionGuardType_EmailConfirmation) {
        println!("请在邮件中核实并批准本次登录。");
        None
    } else if allows(k_EAuthSessionGuardType_None) {
        None
    } else {
        bail!("Steam 未提供支持的登录方式");
    };
    if let Some((kind, label)) = code_method {
        let mut code = hidden(label)?;
        code.make_ascii_uppercase();
        ensure!(
            code.len() == 5 && code.bytes().all(|c| c.is_ascii_alphanumeric()),
            "需要五位登录码"
        );
        login
            .submit_steam_guard_code(kind, std::mem::take(&mut *code))
            .map_err(|_| anyhow::anyhow!("登录确认未通过"))?;
    }
    // Bound the library's polling loop without logging its raw errors
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let _ = tx.send(login.poll_until_tokens());
    });
    rx.recv_timeout(Duration::from_secs(120))
        .map_err(|_| anyhow::anyhow!("登录中断或超过两分钟，未请求新令牌"))?
        .map_err(|err| match err.downcast::<LoginError>() {
            Ok(e) => login_error(e),
            Err(_) => anyhow::anyhow!("获取登录会话失败，未请求新令牌"),
        })
}

fn query(
    client: &Client,
    tokens: &Tokens,
    id: u64,
) -> Result<steamguard::protobufs::service_twofactor::CTwoFactor_Status_Response> {
    let mut req = CTwoFactor_Status_Request::new();
    req.set_steamid(id);
    let reply = client
        .query_status(req, tokens.access_token())
        .map_err(|err| match err {
            TransportError::Unauthorized => anyhow::Error::new(SessionDenied("查询状态")),
            _ => anyhow::anyhow!("状态查询网络错误"),
        })?;
    if denied(reply.result()) {
        return Err(SessionDenied("查询状态").into());
    }
    ensure!(reply.result() == EResult::OK, "Steam 未确认状态");
    Ok(reply.into_response_data())
}

fn enroll(
    client: &Client,
    tokens: &Tokens,
    id: u64,
    name: &str,
    mode: ESessionPersistence,
) -> Result<()> {
    // Ask for one pending enrollment. Only the phone may activate it
    let mut req = CTwoFactor_AddAuthenticator_Request::new();
    req.set_authenticator_type(1);
    req.set_steamid(id);
    req.set_sms_phone_id("1".into());
    req.set_device_identifier(format!("android:{}", uuid::Uuid::new_v4()));
    req.set_version(1);
    let response = client
        .add_authenticator(req, tokens.access_token())
        .map_err(|err| match err {
            TransportError::Unauthorized => anyhow::Error::new(SessionDenied("申请登记")),
            _ => anyhow::anyhow!("登记请求结果未知，请在手机查看"),
        })?;
    let data = response.response_data();
    // Only an unambiguous rejection before issuance permits a second login
    let permission_error = match data.status {
        Some(status) => {
            denied(status.into()) && (response.result() == EResult::OK || denied(response.result()))
        }
        None => denied(response.result()),
    };
    if permission_error
        && !data.has_shared_secret()
        && !data.has_token_gid()
        && !data.has_uri()
        && !data.has_revocation_code()
        && !data.has_identity_secret()
        && !data.has_serial_number()
        && !data.has_secret_1()
        && !data.has_confirm_type()
        && !data.has_phone_number_hint()
    {
        return Err(SessionDenied("申请登记").into());
    }
    ensure!(
        response.result() == EResult::OK,
        "Steam 拒绝登记（{:?}），检查已绑定手机号、现有令牌和限流",
        response.result()
    );
    let data = response.into_response_data();
    ensure!(
        !data.has_status() || data.status() == 1,
        "Steam 未批准登记，状态 {}",
        data.status()
    );
    ensure!(
        data.account_name().eq_ignore_ascii_case(name),
        "Steam 返回的账号与登录名不一致"
    );
    let seed: &[u8; 20] = data
        .shared_secret()
        .try_into()
        .map_err(|_| anyhow::anyhow!("Steam 返回的登录密钥长度异常"))?;
    ensure!(seed.iter().any(|b| *b != 0), "Steam 返回的登录密钥无效");
    match AccountLinkConfirmType::from(data.confirm_type()) {
        AccountLinkConfirmType::SMS => {
            let tail: String = data
                .phone_number_hint()
                .chars()
                .rev()
                .filter(char::is_ascii_digit)
                .take(2)
                .collect();
            if tail.len() == 2 {
                println!(
                    "请核对收到短信的手机尾号 ··{}",
                    tail.chars().rev().collect::<String>()
                );
            } else {
                println!("请查看绑定手机的短信。");
            }
        }
        AccountLinkConfirmType::Email => println!("请查看绑定邮箱的激活邮件。"),
        AccountLinkConfirmType::Unknown(_) => {
            bail!("无法判定激活方式，请只在官方 App 内检查和完成登记")
        }
    }
    let gid = data.token_gid().to_owned();
    let session = if mode == Ephemeral {
        "非持久化"
    } else {
        "持久化"
    };
    println!("Steam 已接受以{session}模式发起的登记。等待 iPhone 激活，后续不会再次发起登记。");
    let uri = otp_uri(name, seed);
    let key = TwoFactorSecret::from_bytes(seed.to_vec());
    drop(data);

    println!("现在在 iPhone 的 {name} 下进入 Steam Guard → 添加验证器。");
    println!("只在官方 App 完成激活。若再次收到激活码且内容不同，先停止共存流程，在手机核实状态。");
    println!("将 iPhone 给出的新恢复码另行安全保存。不要在此输入短信、激活码或恢复码。");
    ensure!(
        prompt("确认手机已启用且新恢复码已保存后输入 DONE，其他输入退出。")? == "DONE",
        "手机激活尚未确认"
    );
    let mut confirmed = false;
    for attempt in 0..5 {
        if attempt > 0 {
            thread::sleep(Duration::from_secs(3));
        }
        if let Ok(status) = query(client, tokens, id) {
            if status.state() != 0 {
                ensure!(
                    gid.is_empty() || status.token_gid().is_empty() || status.token_gid() == gid,
                    "服务器登记标识不一致，不导出"
                );
                confirmed = true;
                break;
            }
        }
    }
    ensure!(confirmed, "未查到已启用的令牌，不导出");
    println!("Steam 已返回非零令牌状态。以下动态码只在本机比对。");
    verify(&key, "iPhone Steam Guard 当前五位动态码（非激活码） ")?;
    println!("登记验证通过 · 已请求{session}会话，Steam 状态与 iPhone 动态码核验通过。");
    println!("请在 1Password 中编辑 {name} 对应的登录条目，添加一次性密码。");
    for _ in 0..4 {
        match prompt(
            "输入 QR 显示 90 秒登记码，输入 V 核验已保存的 1Password 动态码，其他输入退出。",
        )?
        .as_str()
        {
            "QR" => {
                if !show(&uri, false)? {
                    continue;
                }
            }
            "V" => {}
            _ => bail!("未核验 1Password"),
        }
        if verify(&key, "保存条目后，输入 1Password 当前五位动态码 ").is_ok() {
            println!("核对通过 · {name} 的 iPhone 和 1Password 动态码均与本次登记匹配。再用官方登录页验证扫码和推送。");
            return Ok(());
        }
        println!("未验证通过，请核对条目与时钟。可以重新扫码，无需移除令牌。");
    }
    bail!("未确认 1Password，保留 iPhone 令牌")
}

fn verify(key: &TwoFactorSecret, label: &str) -> Result<()> {
    for _ in 0..3 {
        let mut value = hidden(label)?;
        value.make_ascii_uppercase();
        let time = now()?;
        let current = Zeroizing::new(key.generate_code(time));
        if value == current {
            return Ok(());
        }
        println!("未匹配。检查账号，等五位码刷新后立即输入，回车取消本轮核验。");
    }
    bail!("核验失败")
}

fn otp_uri(name: &str, seed: &[u8; 20]) -> Zeroizing<String> {
    // Steam uses a 160-bit secret, exactly 32 Base32 characters without padding
    let name = utf8_percent_encode(name, NON_ALPHANUMERIC);
    let mut uri = Zeroizing::new(String::with_capacity(512));
    use std::fmt::Write;
    write!(uri, "otpauth://totp/Steam:{name}?secret=").unwrap();
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    for block in seed.as_chunks::<5>().0 {
        let bits = block.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
        for i in (0..8).rev() {
            uri.push(alphabet[((bits >> (5 * i)) & 31) as usize] as char);
        }
    }
    uri.push_str("&issuer=Steam");
    uri
}

fn show(uri: &str, demo: bool) -> Result<bool> {
    // The native panel runs on the main thread and borrows the URI only until it closes
    match unsafe { display_qr(uri.as_ptr(), uri.len(), i32::from(demo)) } {
        1 => Ok(true),
        0 => Ok(false),
        _ => bail!("无法渲染二维码"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_demo_uses_steam_label_and_standard_base32() {
        let uri = otp_uri("TwinGuard-DEMO", b"12345678901234567890");
        assert_eq!(uri.as_str(), "otpauth://totp/Steam:TwinGuard%2DDEMO?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Steam");
    }

    #[test]
    fn account_label_cannot_inject_another_parameter() {
        let uri = otp_uri("x?secret=y&z", &[255; 20]);
        assert_eq!(uri.as_str(), "otpauth://totp/Steam:x%3Fsecret%3Dy%26z?secret=77777777777777777777777777777777&issuer=Steam");
    }
}
