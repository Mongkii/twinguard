use crate::{
    ui::{Mode, Panel, Screen, Step, Tone, ENTER},
    Session, Steam, HELP,
};
use anyhow::{bail, ensure, Result};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::{
    io::{self, IsTerminal},
    process::ExitCode,
    sync::mpsc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub(super) use steamguard::protobufs::{
    enums::ESessionPersistence as Persistence,
    service_twofactor::{
        CTwoFactor_AddAuthenticator_Response as Activation, CTwoFactor_Status_Response as Status,
    },
    steammessages_auth_steamclient::EAuthSessionGuardType as Guard,
};
use steamguard::{
    accountlinker::AccountLinkConfirmType, steamapi::EResult, token::TwoFactorSecret,
    transport::TransportError, LoginError,
};
use zeroize::Zeroizing;
use Guard::*;
use Persistence::{
    k_ESessionPersistence_Ephemeral as Ephemeral, k_ESessionPersistence_Persistent as Persistent,
};

const DEMO_SEED: &[u8; 20] = b"12345678901234567890";
extern "C" {
    fn display_qr(bytes: *const u8, len: usize, demo: i32) -> i32;
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

struct Flow {
    mode: Mode,
    step: Step,
    persistent: bool,
    pending: bool,
}

pub(super) fn start() -> ExitCode {
    std::panic::set_hook(Box::new(|_| eprintln!("内部错误，已停止。")));
    let mut flow = Flow {
        mode: Mode::Live,
        step: Step::Ready,
        persistent: false,
        pending: false,
    };
    let result = flow.run();
    // 交互画面退出后只保留结果与必要的后续提示
    let status = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let hint = if flow.pending {
                "登记可能已生效。先在 iPhone 核实状态并保存恢复码，请勿重复移除或登记。"
            } else {
                "未发起新的登记。"
            };
            if io::stdout().is_terminal() && io::stderr().is_terminal() {
                let _ = flow
                    .panel("已停止")
                    .note(Tone::Error, &e.to_string(), hint)
                    .finish("EXIT", "已结束本次操作");
            } else {
                eprintln!("已停止 · {e}。{hint}");
            }
            ExitCode::FAILURE
        }
    };
    if flow.persistent {
        eprintln!("持久化登录提醒 · 在 Steam Guard → 授权设备核对时间，只登出本次 TwinGuard Mac，保留 iPhone。");
    }
    status
}

impl Flow {
    fn panel(&self, title: &str) -> Panel {
        Panel::new(self.mode, self.step, title)
    }

    fn run(&mut self) -> Result<()> {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        match args.as_slice() {
            [arg] if arg == "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            [arg] if arg == "--check" => {
                check_time(&Steam::new()?)?;
                println!("Steam 时间检查通过。");
                return Ok(());
            }
            [arg] if arg == "--demo" => {
                self.mode = Mode::Demo;
                self.step = Step::Vault;
                local_terminal()?;
                let _screen = Screen::open()?;
                return self.demo();
            }
            _ => ensure!(
                args.is_empty(),
                "参数无效。使用 --help 查看用法，请勿传入账号或凭据"
            ),
        }
        local_terminal()?;
        let steam = Steam::new()?;
        let screen = Screen::open()?;
        self.panel("准备登记").wait("正在检查 Steam 连接与时钟…")?;
        check_time(&steam)?;
        let ready = self
            .panel("开始前，请确认")
            .ok("Steam 时钟", "检查通过")
            .instruction("已完成 --demo，已关闭录屏、屏幕共享和终端记录", "")
            .instruction("iPhone、绑定邮箱和手机号可用，已备份恢复码", "")
            .instruction("一次只登记一个账号，目标账号", "已无移动令牌")
            .note(
                Tone::Warn,
                "移除旧令牌会导致 15 天交易和市场限制。",
                "程序不会移除令牌。共存无官方保证。已绑定成功的账号请退出。",
            );
        if ready.choose((ENTER, "确认并登录"), ('Q', "退出"))? == 'Q' {
            drop(screen);
            return self.cancel();
        }

        self.step = Step::Login;
        let name = self
            .panel("登录 Steam")
            .field("会话请求", "非持久化 · Ephemeral")
            .note(
                Tone::Info,
                "请输入 Steam 登录名",
                "请使用登录名，昵称无法用于登录。",
            )
            .ask("账号", "输入 Steam 登录名")?;
        ensure!(
            !name.is_empty() && name.len() <= 128 && name.bytes().all(|c| c.is_ascii_graphic()),
            "无效登录名"
        );

        let completed = match self.attempt(&steam, &name, Ephemeral) {
            Err(e) if e.is::<SessionDenied>() => {
                let panel = self
                    .panel("非持久化会话被拒绝")
                    .field("原因", &e.to_string())
                    .field("可选操作", "仅重试一次持久化登录")
                    .note(
                        Tone::Warn,
                        "也可能是账号权限问题。已收到激活消息请退出核实。",
                        "授权可能保留。即使中断，也请单独撤销本次 TwinGuard Mac 授权。",
                    );
                if panel.choose(('P', "同意持久化登录并重试"), ('Q', "退出"))? == 'Q' {
                    bail!("未切换持久化会话");
                }
                self.persistent = true;
                self.attempt(&steam, &name, Persistent)?
            }
            result => result?,
        };
        drop(screen);
        if !completed {
            return self.cancel();
        }
        self.step = Step::Done;
        let panel = self
            .panel("登记完成")
            .ok("会话请求", self.session_label())
            .ok("iPhone", "令牌状态和动态码已核验")
            .ok("1Password", "动态码核对通过")
            .note(
                Tone::Good,
                "两端动态码都与本次登记匹配。",
                "请在 Steam 官方登录页验证登录码、扫码和推送，并核对授权设备。",
            );
        panel.finish("OK", "本次流程已结束")
    }

    fn cancel(&self) -> Result<()> {
        self.panel("已取消").finish("EXIT", "未发起登记")
    }

    fn demo(&self) -> Result<()> {
        let key = TwoFactorSecret::from_bytes(DEMO_SEED.to_vec());
        let uri = otp_uri("TwinGuard-DEMO", DEMO_SEED);
        loop {
            let panel = || -> Result<Panel> {
                Ok(sample_codes(self.panel("测试 1Password 扫码"), &key)?.note(
                    Tone::Info,
                    "仅使用公开测试密钥。",
                    "请用空白测试条目扫码，核对五位动态码后删除测试条目。",
                ))
            };
            panel()?.wait("请在弹窗中扫码")?;
            show(&uri, true)?;
            if panel()?.choose(('R', "刷新二维码"), ('Q', "结束演练"))? == 'Q' {
                return Ok(());
            }
        }
    }

    fn session_label(&self) -> &'static str {
        if self.persistent {
            "持久化 · Persistent"
        } else {
            "非持久化 · Ephemeral"
        }
    }

    fn attempt(&mut self, steam: &Steam, name: &str, mode: Persistence) -> Result<bool> {
        let session = self.login(steam, name, mode)?;
        let status = query(&session)?;
        ensure!(
            status.has_state() && status.state() == 0,
            "当前存在移动令牌或状态不明确，未发起登记"
        );
        ensure!(
            !status.has_authenticator_allowed() || status.authenticator_allowed(),
            "Steam 暂不允许添加令牌"
        );
        let panel = self
            .panel("核对目标账号")
            .field("Steam 登录名", name)
            .field("SteamID", &session.id.to_string())
            .ok("移动令牌", "尚未启用")
            .note(
                Tone::Warn,
                "请核对 iPhone 当前登录的账号。",
                "确认登录名和 SteamID 无误后，再申请新令牌。",
            );
        if panel.choose(('Y', "确认账号并申请新令牌"), ('Q', "取消"))? == 'Q' {
            return Ok(false);
        }
        self.panel("申请登记")
            .wait("正在申请一次新令牌，请勿重复操作…")?;
        // 结果不确定时保留手机核实提醒，禁止自动重试
        let response = register(&session, name);
        self.pending = !matches!(&response, Err(e) if e.is::<SessionDenied>());
        let data = response?;
        self.step = Step::Phone;
        let channel = activation_channel(&data)?;
        let gid = data.token_gid().to_owned();
        let seed: &[u8; 20] = data
            .shared_secret()
            .try_into()
            .map_err(|_| anyhow::anyhow!("Steam 返回的登录密钥长度异常"))?;
        ensure!(seed.iter().any(|b| *b != 0), "Steam 返回的登录密钥无效");
        let uri = otp_uri(name, seed);
        let key = TwoFactorSecret::from_bytes(seed.to_vec());
        drop(data);

        let panel = self
            .panel("在 iPhone 上激活令牌")
            .instruction("打开 Steam App，切换到 ", name)
            .instruction("进入 Steam Guard，选择 ", "添加验证器")
            .instruction("在手机上完成激活，单独保存 ", "新恢复码")
            .ok(
                "登记已受理",
                &format!("{}  ·  {channel}", self.session_label()),
            )
            .note(
                Tone::Warn,
                "只在 Steam App 输入激活码。请勿在终端输入恢复码。",
                "若再次收到不同的激活码，请停止并在手机核实状态。",
            );
        ensure!(
            panel.choose((ENTER, "确认手机已启用且新恢复码已保存"), ('Q', "退出"))? == ENTER,
            "手机激活尚未确认"
        );
        self.panel("确认手机激活状态")
            .wait("只查询状态，不会再次申请登记…")?;
        confirm_phone(&session, &gid)?;
        self.verify(&key, "iPhone Steam Guard")?;
        self.step = Step::Vault;
        self.vault(&key, name, &uri)?;
        self.pending = false;
        Ok(true)
    }

    fn login(&self, steam: &Steam, name: &str, mode: Persistence) -> Result<Session> {
        let panel = self
            .panel("输入登录密码")
            .field("Steam 登录名", name)
            .field("会话请求", self.session_label())
            .note(
                Tone::Info,
                "每个字符显示一个圆点，可用退格修改。",
                "请直接在本机输入，不要将密码作为命令行参数。",
            );
        let password = panel.masked("密码", "输入 Steam 密码")?;
        self.panel("登录 Steam").wait("正在请求登录…")?;
        let response = steam.begin(name, &password, mode);
        drop(password);
        let (mut login, methods) = response?;
        let allows = |kind| methods.contains(&kind);
        let approval = if allows(k_EAuthSessionGuardType_EmailCode)
            || allows(k_EAuthSessionGuardType_DeviceCode)
        {
            let (method, label) = if allows(k_EAuthSessionGuardType_EmailCode) {
                (
                    k_EAuthSessionGuardType_EmailCode,
                    "查看 Steam 邮件中的五位登录码",
                )
            } else {
                (
                    k_EAuthSessionGuardType_DeviceCode,
                    "查看 Steam App 中的五位登录码",
                )
            };
            let panel = self.panel("确认本次登录").field("账号", name).note(
                Tone::Info,
                label,
                "此处只接受登录码。请勿输入激活码或恢复码。",
            );
            let mut code = if method == k_EAuthSessionGuardType_EmailCode {
                loop {
                    let input = panel.visible_or_empty("登录码", "输入五位邮件登录码")?;
                    if !input.trim().is_empty() {
                        break input;
                    }
                }
            } else {
                panel.masked("登录码", "输入五位登录码")?
            };
            code.make_ascii_uppercase();
            ensure!(
                code.len() == 5 && code.bytes().all(|c| c.is_ascii_alphanumeric()),
                "需要五位登录码"
            );
            login.submit(method, std::mem::take(&mut *code))?;
            "正在核实登录状态…"
        } else if allows(k_EAuthSessionGuardType_DeviceConfirmation) {
            "请在 Steam App 核实并批准本次登录。"
        } else if allows(k_EAuthSessionGuardType_EmailConfirmation) {
            "请在邮件中核实并批准本次登录。"
        } else if allows(k_EAuthSessionGuardType_None) {
            "正在核实登录状态…"
        } else {
            bail!("Steam 未提供支持的登录方式");
        };
        self.panel("等待登录确认")
            .field("账号", name)
            .field("等待时限", "2 分钟")
            .wait(approval)?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let _ = tx.send(login.poll());
        });
        let tokens = rx
            .recv_timeout(Duration::from_secs(120))
            .map_err(|_| anyhow::anyhow!("登录中断或超过两分钟，未请求新令牌"))??;
        steam.session(tokens)
    }

    fn verify(&self, key: &TwoFactorSecret, source: &str) -> Result<()> {
        let mut retries = 3;
        while retries > 0 {
            let mut panel = self
                .panel(&format!("核验 {source} 动态码"))
                .ok("令牌状态", "已启用");
            if retries < 3 {
                panel = panel.note(
                    Tone::Error,
                    "动态码未匹配，请检查账号和时间。",
                    &format!("还可输入 {retries} 次。请在刷新后立即输入。"),
                );
            } else {
                panel = panel.note(
                    Tone::Info,
                    "五位动态码只在本机比对。",
                    "请查看当前五位动态码，切勿输入短信或恢复码。",
                );
            }
            let mut value = panel.visible_or_empty("动态码", "输入当前五位动态码")?;
            if value.is_empty() {
                continue;
            }
            value.make_ascii_uppercase();
            let current = Zeroizing::new(key.generate_code(now()?));
            if value == current {
                return Ok(());
            }
            retries -= 1;
        }
        bail!("动态码核验失败")
    }

    fn vault(&self, key: &TwoFactorSecret, name: &str, uri: &str) -> Result<()> {
        let mut retry = false;
        for _ in 0..4 {
            let mut panel = self
                .panel("添加到 1Password")
                .ok("登记验证通过", self.session_label())
                .instruction("在 1Password 打开 ", name)
                .instruction("添加一次性密码，扫码后 ", "保存条目");
            panel = if retry {
                panel.note(
                    Tone::Error,
                    "未确认 1Password 动态码。",
                    "请核对条目与时钟。可以重新扫码，无需移除令牌。",
                )
            } else {
                panel.note(
                    Tone::Warn,
                    "二维码等同于密钥，请勿截图或分享。",
                    "仅用 1Password 扫描。窗口 90 秒后自动隐藏。",
                )
            };
            if panel.choose((ENTER, "显示二维码"), ('V', "直接核验"))? == ENTER
                && !show(uri, false)?
            {
                continue;
            }
            if self.verify(key, "1Password").is_ok() {
                return Ok(());
            }
            retry = true;
        }
        bail!("未确认 1Password，保留 iPhone 令牌")
    }
}

fn sample_codes(panel: Panel, key: &TwoFactorSecret) -> Result<Panel> {
    let time = now()?;
    Ok(panel
        .field(
            "当前码",
            &format!(
                "{}  ·  显示时剩余 {} 秒",
                key.generate_code(time),
                30 - time % 30
            ),
        )
        .field("下一组", &key.generate_code(time + 30)))
}

fn check_time(steam: &Steam) -> Result<()> {
    ensure!(
        steam.time()?.abs_diff(now()?) <= 8,
        "Mac 时间与 Steam 偏差过大，请开启自动设置时间"
    );
    Ok(())
}

fn local_terminal() -> Result<()> {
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
    Ok(())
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

pub(super) fn login_error(e: LoginError) -> anyhow::Error {
    match e {
        LoginError::BadCredentials => anyhow::anyhow!("Steam 拒绝了账号或密码"),
        LoginError::TooManyAttempts => anyhow::anyhow!("Steam 已限流，请稍后再试"),
        LoginError::UnknownEResult(code) if denied(code) => SessionDenied("登录").into(),
        _ => anyhow::anyhow!("Steam 登录请求失败，检查网络和账号状态"),
    }
}

fn query(session: &Session) -> Result<Status> {
    let (result, data) = session.query().map_err(|err| match err {
        TransportError::Unauthorized => anyhow::Error::new(SessionDenied("查询状态")),
        _ => anyhow::anyhow!("状态查询网络错误"),
    })?;
    if denied(result) {
        return Err(SessionDenied("查询状态").into());
    }
    ensure!(result == EResult::OK, "Steam 未确认状态");
    Ok(data)
}

fn register(session: &Session, name: &str) -> Result<Activation> {
    let (result, data) = session.add().map_err(|err| match err {
        TransportError::Unauthorized => anyhow::Error::new(SessionDenied("申请登记")),
        _ => anyhow::anyhow!("登记请求结果未知，请在手机查看"),
    })?;

    // Only an unambiguous rejection before issuance permits a second login
    let permission_error = match data.status {
        Some(status) => denied(status.into()) && (result == EResult::OK || denied(result)),
        None => denied(result),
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
        result == EResult::OK,
        "Steam 拒绝登记（{:?}），检查已绑定手机号、现有令牌和限流",
        result
    );

    ensure!(
        !data.has_status() || data.status() == 1,
        "Steam 未批准登记，状态 {}",
        data.status()
    );
    ensure!(
        data.account_name().eq_ignore_ascii_case(name),
        "Steam 返回的账号与登录名不一致"
    );
    Ok(data)
}

fn activation_channel(data: &Activation) -> Result<String> {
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
                Ok(format!("短信 ··{}", tail.chars().rev().collect::<String>()))
            } else {
                Ok("绑定手机短信".into())
            }
        }
        AccountLinkConfirmType::Email => Ok("绑定邮箱的激活邮件".into()),
        AccountLinkConfirmType::Unknown(_) => {
            bail!("无法判定激活方式，请只在官方 App 内检查和完成登记")
        }
    }
}

fn confirm_phone(session: &Session, gid: &str) -> Result<()> {
    for attempt in 0..5 {
        if attempt > 0 {
            thread::sleep(Duration::from_secs(3));
        }
        let Ok(status) = query(session) else {
            continue;
        };
        if status.state() == 0 {
            continue;
        }
        ensure!(
            gid.is_empty() || status.token_gid().is_empty() || status.token_gid() == gid,
            "服务器登记标识不一致，不导出"
        );
        return Ok(());
    }
    bail!("未查到已启用的令牌，不导出")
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
