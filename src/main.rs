mod flow;
mod ui;

use anyhow::Result;
use flow::{Activation, Guard, Persistence, Status};
use std::{process::ExitCode, time::Duration};
use steamguard::{
    protobufs::{
        service_twofactor::{CTwoFactor_AddAuthenticator_Request, CTwoFactor_Status_Request},
        steammessages_auth_steamclient::EAuthTokenPlatformType,
    },
    steamapi::{get_server_time, EResult, TwoFactorClient},
    token::Tokens,
    transport::{TransportError, WebApiTransport},
    DeviceDetails, UserLogin,
};

const HELP: &str = "TwinGuard 0.2 · macOS
--demo   离线测试 1Password 扫码
--check  仅检查 Steam 连接与时钟
无参数   正式登记一个账号。请勿在命令行附带凭据。";

fn main() -> ExitCode {
    flow::start()
}

struct Steam(WebApiTransport);
struct Login(UserLogin<WebApiTransport>);
struct Session {
    client: TwoFactorClient<WebApiTransport>,
    tokens: Tokens,
    id: u64,
}

impl Steam {
    fn new() -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| anyhow::anyhow!("无法初始化 HTTPS"))?;
        Ok(Self(WebApiTransport::new(http)))
    }

    fn time(&self) -> Result<u64> {
        get_server_time(self.0.clone())
            .map(|clock| clock.server_time())
            .map_err(|_| anyhow::anyhow!("Steam 时间服务不可用，请检查网络，暂勿移除令牌"))
    }

    fn begin(&self, name: &str, password: &str, mode: Persistence) -> Result<(Login, Vec<Guard>)> {
        let mut login = UserLogin::new(
            self.0.clone(),
            DeviceDetails {
                friendly_name: "TwinGuard Mac".to_owned(),
                platform_type: EAuthTokenPlatformType::k_EAuthTokenPlatformType_MobileApp,
                os_type: -600,
                gaming_device_type: 528,
            },
        );
        let methods = login
            .begin_auth_via_credentials(name, password, mode)
            .map_err(flow::login_error)?;
        Ok((
            Login(login),
            methods.into_iter().map(|m| m.confirmation_type).collect(),
        ))
    }

    fn session(&self, tokens: Tokens) -> Result<Session> {
        let id = tokens
            .access_token()
            .decode()
            .ok()
            .and_then(|data| data.sub.parse::<u64>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(|| anyhow::anyhow!("无法核实登录身份"))?;
        Ok(Session {
            client: TwoFactorClient::new(self.0.clone()),
            tokens,
            id,
        })
    }
}

impl Login {
    fn submit(&mut self, method: Guard, code: String) -> Result<()> {
        self.0
            .submit_steam_guard_code(method, code)
            .map_err(|_| anyhow::anyhow!("登录确认未通过"))?;
        Ok(())
    }

    fn poll(mut self) -> Result<Tokens> {
        self.0
            .poll_until_tokens()
            .map_err(|err| match err.downcast::<steamguard::LoginError>() {
                Ok(e) => flow::login_error(e),
                Err(_) => anyhow::anyhow!("获取登录会话失败，未请求新令牌"),
            })
    }
}

impl Session {
    fn query(&self) -> Result<(EResult, Status), TransportError> {
        let mut req = CTwoFactor_Status_Request::new();
        req.set_steamid(self.id);
        let reply = self.client.query_status(req, self.tokens.access_token())?;
        Ok((reply.result(), reply.into_response_data()))
    }

    fn add(&self) -> Result<(EResult, Activation), TransportError> {
        let mut req = CTwoFactor_AddAuthenticator_Request::new();
        req.set_authenticator_type(1);
        req.set_steamid(self.id);
        req.set_sms_phone_id("1".into());
        req.set_device_identifier(format!("android:{}", uuid::Uuid::new_v4()));
        req.set_version(1);
        let reply = self
            .client
            .add_authenticator(req, self.tokens.access_token())?;
        Ok((reply.result(), reply.into_response_data()))
    }
}
