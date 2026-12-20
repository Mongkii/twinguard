use anyhow::{ensure, Result};
use ratatui::{
    backend::{Backend, CrosstermBackend},
    layout::{
        Constraint::{Length, Max, Min},
        Layout,
    },
    style::{Color, Stylize},
    text::Line,
    widgets::{Block, BorderType, Padding, Paragraph, Tabs, Wrap},
    Terminal,
};
use rustix::termios::{
    self, LocalModes as Local, OptionalActions::Flush, SpecialCodeIndex as Code, Termios,
};
use std::io::{self, IsTerminal, Read, Write};
use zeroize::Zeroizing;

const STEPS: [&str; 5] = ["准备", "登录", "手机激活", "1Password", "完成"];

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Live,
    Demo,
}

#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Info = 80,
    Good = 78,
    Warn = 222,
    Error = 210,
}

#[derive(Clone, Copy)]
pub(crate) enum Step {
    Ready,
    Login,
    Phone,
    Vault,
    Done,
}

pub(crate) const ENTER: char = '\n';

// 仅在选择操作时逐键读取，离开当前界面前恢复原有终端设置
struct KeyMode(Termios);

impl KeyMode {
    fn open() -> io::Result<Self> {
        let saved = termios::tcgetattr(io::stdin())?;
        let mut raw = saved.clone();
        raw.local_modes
            .remove(Local::ICANON | Local::ECHO | Local::ECHONL | Local::ISIG | Local::IEXTEN);
        raw.special_codes[Code::VMIN] = 1;
        raw.special_codes[Code::VTIME] = 0;
        // 跨页面丢弃残留按键，避免连按误确认
        termios::tcsetattr(io::stdin(), Flush, &raw)?;
        Ok(Self(saved))
    }
}

impl Drop for KeyMode {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(io::stdin(), Flush, &self.0);
    }
}

fn ansi() -> bool {
    io::stdout().is_terminal() && std::env::var("TERM").as_deref() != Ok("dumb")
}

pub(crate) struct Screen(bool);
const LEAVE: &str = "\x1b[0m\x1b[?1049l";

// 信号处理只使用异步信号安全的系统调用
extern "C" fn interrupt(sig: libc::c_int) {
    unsafe {
        libc::write(libc::STDOUT_FILENO, LEAVE.as_ptr().cast(), LEAVE.len());
        let hint = concat!(
            "已中断。如已申请登记，请在 iPhone 核实状态。",
            "如已按 R 重新登录，请撤销本次 TwinGuard Mac 授权。\n"
        );
        libc::write(libc::STDERR_FILENO, hint.as_ptr().cast(), hint.len());
        libc::_exit(128 + sig);
    }
}

impl Screen {
    pub(crate) fn open() -> Result<Self> {
        let screen = Self(ansi());
        if screen.0 {
            unsafe {
                libc::signal(libc::SIGINT, interrupt as *const () as libc::sighandler_t);
            }
            print!("\x1b[?1049h");
            io::stdout().flush()?;
        }
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
            }
            let _ = io::stdout().write_all(LEAVE.as_bytes());
        }
    }
}

pub(crate) struct Panel {
    mode: Mode,
    step: Step,
    title: String,
    lines: Vec<Line<'static>>,
    instructions: usize,
}

impl Panel {
    pub(crate) fn new(mode: Mode, step: Step, title: &str) -> Self {
        Self {
            mode,
            step,
            title: title.into(),
            lines: vec![],
            instructions: 0,
        }
    }

    pub(crate) fn field(mut self, label: &str, value: &str) -> Self {
        self.lines.push(Line::from(vec![
            format!("  {label}  ").cyan(),
            value.to_owned().bold(),
        ]));
        self
    }

    pub(crate) fn ok(mut self, label: &str, value: &str) -> Self {
        self.lines.push(Line::from(vec![
            format!("✓ {label}  ").green(),
            value.to_owned().into(),
        ]));
        self
    }

    pub(crate) fn instruction(mut self, body: &str, focus: &str) -> Self {
        self.instructions += 1;
        self.lines.push(Line::from(vec![
            format!("{}  ", self.instructions).cyan(),
            body.to_owned().into(),
            focus.to_owned().bold(),
        ]));
        self
    }

    pub(crate) fn note(mut self, tone: Tone, head: &str, hint: &str) -> Self {
        self.lines.push(Line::default());
        self.lines.push(
            Line::from(format!(
                "{}  {head}",
                match tone {
                    Tone::Good => "✓",
                    Tone::Info => "i",
                    _ => "!",
                }
            ))
            .fg(Color::Indexed(tone as u8))
            .bold(),
        );
        if !hint.is_empty() {
            self.lines.push(Line::from(hint.to_owned()));
        }
        self
    }

    fn brand(&self) -> Line<'static> {
        let mut brand = Line::from("TwinGuard".bold());
        if self.mode == Mode::Demo {
            brand.push_span(" · DEMO · 功能测试".yellow());
        }
        brand
    }

    fn plain(&self, action: &Line) -> Result<()> {
        let mut out = io::stdout().lock();
        writeln!(out, "\n{} · {}", self.brand(), self.title)?;
        for line in &self.lines {
            writeln!(out, "{line}")?;
        }
        writeln!(out, "{action}")?;
        out.flush()?;
        Ok(())
    }

    fn draw(&self, action: Line, input: bool) -> Result<()> {
        if !ansi() {
            return self.plain(&action);
        }
        let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        let window = terminal.size()?;
        if window.width < 40 || window.height < 18 {
            return self.plain(&action);
        }
        terminal.backend_mut().clear()?;
        terminal.draw(|frame| {
            let full = frame.area();
            let area = full.centered(Max(84), Max(if full.width >= 76 { 16 } else { 18 }));
            let compact = area.width < 66;
            let action_height = if action.width() > area.width as usize {
                2
            } else {
                1
            };
            let [header, nav, main, keys, prompt] = Layout::vertical([
                Length(1),
                Length(1),
                Min(1),
                Length(action_height),
                Length(if input { 1 } else { 0 }),
            ])
            .areas(area);
            let mut brand = self.brand();
            brand.spans.insert(0, " ▰▰ ".cyan());
            frame.render_widget(brand, header);
            let step = self.step as usize;
            if self.mode == Mode::Demo {
                frame.render_widget(" 公开测试码 · 请勿用于真实账号", nav);
            } else if compact {
                frame.render_widget(
                    Line::from(format!(" {}/5  {}", step + 1, STEPS[step])).cyan(),
                    nav,
                );
            } else {
                frame.render_widget(
                    Tabs::new(STEPS.iter().enumerate().map(|(i, title)| {
                        if i < step {
                            format!("✓ {title}").green()
                        } else {
                            format!("{} {title}", i + 1).into()
                        }
                    }))
                    .select(step)
                    .highlight_style(ratatui::style::Style::new().black().on_cyan().bold())
                    .divider(" → ".dark_gray()),
                    nav,
                );
            }
            let title = format!(" {} ", self.title);
            let block = if compact {
                Block::new().title(title.bold())
            } else {
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .padding(Padding::new(2, 2, 1, 0))
                    .title(title.bold().cyan())
                    .border_style(Color::DarkGray)
            };
            frame.render_widget(
                Paragraph::new(self.lines.clone())
                    .block(block)
                    .wrap(Wrap { trim: false }),
                main,
            );
            frame.render_widget(Paragraph::new(action).wrap(Wrap { trim: true }), keys);
            if input {
                frame.render_widget("❯ ".cyan(), prompt);
                frame.set_cursor_position((prompt.x + 2, prompt.y));
            }
            if std::env::var_os("NO_COLOR").is_some_and(|s| !s.is_empty()) {
                for cell in &mut frame.buffer_mut().content {
                    cell.set_style(ratatui::style::Style::reset());
                }
            }
        })?;
        Ok(())
    }

    fn prompt(&self, action: &str, caption: &str) -> Result<()> {
        self.draw(
            Line::from(vec![
                action.cyan().bold(),
                format!("  {caption}    ").into(),
                "↵ 提交   Ctrl+C 退出".dark_gray(),
            ]),
            true,
        )
    }

    pub(crate) fn visible(&self, action: &str, caption: &str) -> Result<Zeroizing<String>> {
        loop {
            self.prompt(action, caption)?;
            let mut line = Zeroizing::new(String::new());
            ensure!(io::stdin().read_line(&mut line)? > 0, "终端已关闭");
            if !line.trim().is_empty() {
                let len = line.trim_end_matches(['\r', '\n']).len();
                line.truncate(len);
                return Ok(line);
            }
        }
    }

    // 只有界面上列出的两个按键可以触发操作
    pub(crate) fn choose(
        &self,
        (primary, caption): (char, &str),
        (secondary, label): (char, &str),
    ) -> Result<char> {
        let mode = KeyMode::open()?;
        let action = if primary == ENTER {
            "↵ 回车".to_owned()
        } else {
            primary.to_string()
        };
        self.draw(
            Line::from(vec![
                action.cyan().bold(),
                format!(" {caption}   ").into(),
                secondary.to_string().magenta().bold(),
                format!(" {label}").into(),
                if secondary == 'Q' {
                    "".into()
                } else {
                    "    Ctrl+C 退出".dark_gray()
                },
            ]),
            true,
        )?;
        let mut input = io::stdin().lock();
        let mut buf = [0; 64];
        loop {
            let n = input.read(&mut buf)?;
            let bytes = &buf[..n];
            if bytes.contains(&3) {
                // Ctrl+C 先恢复终端，再调用原有中断处理逻辑
                drop(mode);
                unsafe {
                    libc::raise(libc::SIGINT);
                }
                anyhow::bail!("已中断");
            }
            match bytes {
                [] | [4] => anyhow::bail!("终端已关闭"),
                [c] => {
                    let key = if *c == b'\r' {
                        ENTER
                    } else {
                        char::from(*c).to_ascii_uppercase()
                    };
                    if key == primary || key == secondary {
                        return Ok(key);
                    }
                }
                // 忽略方向键、功能键和整段粘贴，不将它们当作确认
                _ => {}
            }
        }
    }

    pub(crate) fn masked(&self, action: &str, caption: &str) -> Result<Zeroizing<String>> {
        loop {
            self.prompt(action, &format!("{caption} · 掩码输入"))?;
            let config = rpassword::ConfigBuilder::new()
                .password_feedback_mask('•')
                .build();
            let input = Zeroizing::new(rpassword::read_password_with_config(config)?);
            if !input.is_empty() {
                return Ok(input);
            }
        }
    }

    pub(crate) fn wait(&self, caption: &str) -> Result<()> {
        self.draw(Line::from(caption).cyan(), false)
    }

    pub(crate) fn finish(&self, action: &str, caption: &str) -> Result<()> {
        self.plain(&Line::from(format!("{action} · {caption}")))
    }
}
