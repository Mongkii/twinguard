# TwinGuard for macOS

> [!TIP]
> 自从 1Password 支持展示 Steam 验证码后，我一直在找能让 1Password 与手机上 Steam Guard 共存的方案
>
> 找到网友做的 [Jasperhino/twinguard](https://github.com/Jasperhino/twinguard)。能满足我需求，但 AI 审查发现代码存在一些问题。于是我做了这个版本
>
> 功能：
> - 在手机绑定 Steam Guard 的同时，提取动态验证码的相关参数。其他三方密码管理器能使用该参数生成验证码
> - 绑定后 Steam Guard 仍与你手机关联，不会像 steamguard-cli 一样只能绑定电脑
>
> 特点：
> - 基于原 repo，让 AI 做了全面的安全性审查和 bug fix
> - 不在电脑上存储任何中间产物、临时文件
> - 交互式操作流程，界面友好
>
> 注意：
> - 不支持从现有的 Steam Guard 提取，必须重新绑定
> - 仅针对个人需求做了 mac 版本。要支持其他平台，请让你的 AI 帮忙
> - 如果不清楚如何构建、运行，也请让你的 AI 帮忙

在为自己的 Steam 账号**新登记**移动令牌时，用 iPhone 上的 Steam App 完成激活，再将同一次登记的五位登录码配置到 1Password。扫码登录、推送和交易确认仍由 Steam App 处理。每次运行只处理一个账号。

> [!IMPORTANT]
> **已绑定且两端验证码一致的账号无需再次运行。** TwinGuard 无法读取已有令牌，也无法在进程退出后重新显示登记二维码。[Steam 官方仅支持一个移动验证器](https://help.steampowered.com/en/faqs/view/7EFD-3CAE-64D3-1C31)，手机能否沿用待激活登记取决于服务端行为。[移除现有令牌会限制交易和社区市场 15 天](https://help.steampowered.com/en/faqs/view/348C-AB68-0C94-5442)。请先完成下方演练。

## 从源码构建

已在 Apple Silicon Mac 上用 Rust 1.100.1 构建。需要 Git、Rust 和 Cargo，以及 Xcode Command Line Tools。项目用 Objective-C 调用 AppKit 和 Core Image，显示二维码需要本机图形桌面。

1. 运行 `xcode-select -p` 检查 Apple 工具链，如未安装则运行 `xcode-select --install`。可通过 [rustup](https://rustup.rs/) 安装 Rust，完成后用 `rustc --version` 和 `cargo --version` 检查环境。
2. 使用 Git 克隆项目。已有本地副本时，直接进入含 `Cargo.toml` 的仓库根目录。

   ```sh
   git clone git@github.com:Mongkii/twinguard.git
   cd twinguard
   ```

3. 在仓库根目录执行以下命令。首次构建需要联网下载锁定的依赖。测试使用公开样例，不登录 Steam。

   ```sh
   cargo build --release --locked
   cargo test --release --locked
   ./target/release/twinguard --help
   ```

构建产物为 `target/release/twinguard`。以下命令均在仓库根目录执行。交互界面由 Ratatui 绘制。建议使用至少 80 列、24 行的终端。窗口不足 40 列或 18 行时，程序切换到纯文本提示。设置 `NO_COLOR=1` 可关闭颜色，按 Ctrl+C 可中止操作。

选择操作时，按屏幕列出的快捷键即可。字母不区分大小写，无需再按回车。只有列出回车选项时，回车才会触发操作。登录名、密码和验证码用回车提交，留空不会取消或消耗核验次数。密码和 Steam App 登录确认码用圆点遮挡。Steam 邮件登录码、核验 iPhone 和 1Password 时输入的五位动态码均明文显示，可用退格修改。

## 连接检查与扫码演练

```sh
./target/release/twinguard --check
./target/release/twinguard --demo
```

- `--check` 只访问 Steam 公共时间接口。若失败，先检查网络和 Mac 的自动时间设置。
- `--demo` 使用公开测试密钥。打开 iPhone 上的 1Password，新建空白测试登录条目，选择「添加更多 → 一次性密码」，点击二维码图标扫描 Mac 弹窗。不要把演练码存进真实账号。关闭弹窗后对照终端的五位码，按 `R` 刷新或按 `Q` 退出。放弃编辑或删除测试条目。
- 若看到普通六位数字，或连续两轮都对不上，先检查 1Password 版本和两台设备的时间。确认演练通过后再继续。参阅 [1Password 扫码说明](https://support.1password.com/one-time-passwords/) 和 [Steam 五位码支持说明](https://www.1password.community/1password-at-home-31/details-on-how-to-add-steam-guard-codes-26232)。

## 正式登记

只有 `--demo` 会在终端标题中显示 **DEMO · 功能测试**。正式登记时不显示环境标识。确认 iPhone 已登录目标账号，能访问绑定邮箱和手机号，已备份现有恢复码。关闭录屏、屏幕共享和终端记录。请在本机交互式终端运行，勿将账号、密码或验证码放进命令行参数。

```sh
./target/release/twinguard
```

1. **核对账号。** 等待时钟检查通过。如果确实需要重新登记且接受 15 天限制，在 iPhone 的 Steam Guard 设置中移除当前账号的旧令牌。已无移动令牌可跳过移除。按回车登录，或按 `Q` 退出。
2. **申请新令牌。** 按提示输入 Steam 登录名、密码并完成登录确认。核对登录名、SteamID 和 iPhone 当前账号，按 `Y` 才会发起登记，按 `Q` 取消，回车无效。保持终端打开。
3. **在 iPhone 激活。** 按提示检查短信或邮箱，在同一账号的 Steam Guard 中选择「添加验证器」。激活码只在官方 App 中输入。若收到两条同用途但内容不同的激活码，停止共存操作，先核实手机端状态。
4. **验证手机。** 独立保存 iPhone 显示的新恢复码。激活完成后在终端按回车确认，等待 Steam 状态检查通过，再输入 iPhone 上显示的五位动态码。此码只在本机核对。
5. **登记到 1Password。** 在对应登录条目中添加「一次性密码」。在终端按回车显示二维码，用 1Password 扫描并保存。二维码等同于密钥，请勿截图或分享。弹窗会在 90 秒后隐藏。点击「已扫码，返回终端」后输入 1Password 当前五位码。若弹窗已自动隐藏，按 `V` 直接核验，或按回车再次显示。
6. **验收。** 看到「核对通过」后，等下一轮再比对两端动态码。在自己打开的 [Steam 官方登录页](https://store.steampowered.com/login/) 验证登录码、扫码和推送。只批准自己发起的请求。交易确认留到真实交易时验证。

多个账号请逐个操作。每次先切换 iPhone 账号和 1Password 条目，确认当前账号已完成验收再开始下一次。每个账号都有独立的二维码和恢复码。

### 登录会话与授权清理

默认情况下，程序不会请求 Steam 保留登录状态。Steam 的登录响应未确认授权的实际有效期，请在操作结束后检查已授权设备。

若 Steam 拒绝访问且没有令牌已发放的迹象，程序会提供一次重新登录的机会。权限拒绝也可能源自账号限制。已收到激活消息时请按 `Q` 退出并检查手机。否则可按 `R` 同意并重新登录，回车无效。重试后的授权在退出程序后可能仍然有效。无论成功、失败或中途退出，请在 Steam Guard 的授权设备中核对登录时间，单独登出本次 `TwinGuard Mac` 会话，保留 iPhone。

## 遇到问题

| 情况 | 建议操作 |
| --- | --- |
| 登录失败或被限流 | 停止重试。如果已移除旧令牌，优先在 iPhone 官方 App 内恢复保护。 |
| 登记超时、状态不明或手机码不匹配 | 不要重复移除令牌。先在手机确认状态并保存恢复码，无法访问时联系 [Steam 支持](https://help.steampowered.com/)。 |
| 仅 1Password 码不匹配 | 保持程序打开，核对条目和时间，等刷新后再核验。可在提示处重新扫码，最多四轮。 |
| 已关闭程序，尚未完成扫码 | 程序没有可恢复的密钥文件。保留手机上有效的令牌，不要为了测试重复登记。 |

## 数据与构建清理

- 程序在内存中生成登记二维码，仅包含登录用的密钥及账号标签。不会将密钥、恢复码或会话写入项目文件，也不主动写入剪贴板。终端会显示登录名和 SteamID。系统缓存、第三方录屏和外部代理由运行环境管理。
- 正式登录使用 Steam API。客户端遵循系统及环境代理配置，请只在可信环境下运行。将密码与动态码放在同一保险库会增加保险库失守的影响，请另行保护恢复途径。
- 在仓库根目录运行 `cargo clean` 可清理项目构建目录，**包括其中的可执行文件**。如需保留程序，请先将它复制到其他目录。Cargo 的共享依赖缓存由 Cargo 管理。

## 源码与依赖

基于 [Jasperhino/twinguard 的 8410a32](https://github.com/Jasperhino/twinguard/tree/8410a321595a19578221d7ce3254e1a689979fac) 改写。参见 [正式版 Steam 通信](src/main.rs)、[登记流程](src/flow.rs)、[终端界面](src/ui.rs)、[macOS 二维码窗口](src/qr.m) 和 [原生构建脚本](build.rs)。

保留 [Cargo.lock](Cargo.lock) 和 [本地 steamguard 0.14.2](vendor/steamguard/) 才能按本项目的会话策略构建。依赖中的 [userlogin.rs](vendor/steamguard/src/userlogin.rs) 和 [refresher.rs](vendor/steamguard/src/refresher.rs) 已修改，用于指定会话模式并识别权限错误。其余依赖文件含上游测试样例及 [MIT](vendor/steamguard/LICENSE-MIT) 和 [Apache 2.0](vendor/steamguard/LICENSE-APACHE) 许可。
