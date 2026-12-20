use anyhow::{bail, Result};
use ratatui::{
    backend::{Backend, CrosstermBackend},
    crossterm::{
        event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
        terminal,
    },
    layout::{
        Constraint::{Length, Max, Min},
        Layout, Rect,
    },
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Padding, Paragraph, Tabs, Wrap},
    DefaultTerminal, Frame, Terminal,
};
use rustix::termios::{
    self, LocalModes as Local, OptionalActions::Flush, SpecialCodeIndex as Code, Termios,
};
use std::{
    io::{self, IsTerminal, Read, Write},
    sync::OnceLock,
    time::Duration,
};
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

// 交互时逐键读取，离开当前界面前恢复原有终端设置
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
static ORIGINAL_TTY: OnceLock<(Termios, bool)> = OnceLock::new();
const LEAVE: &str = "\x1b[0m\x1b[?1049l";

// 信号处理只使用异步信号安全的系统调用
extern "C" fn interrupt(sig: libc::c_int) -> ! {
    unsafe {
        // 信号中断时不会执行 KeyMode::drop
        if let Some((saved, alternate)) = ORIGINAL_TTY.get() {
            let _ = termios::tcsetattr(rustix::stdio::stdin(), Flush, saved);
            if *alternate {
                libc::write(libc::STDOUT_FILENO, LEAVE.as_ptr().cast(), LEAVE.len());
            }
        }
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
        let _ = ORIGINAL_TTY.set((termios::tcgetattr(io::stdin())?, screen.0));
        unsafe {
            libc::signal(libc::SIGINT, interrupt as *const () as libc::sighandler_t);
        }
        if screen.0 {
            print!("\x1b[?1049h");
            io::stdout().flush()?;
        }
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        unsafe {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
        }
        if self.0 {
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

    pub(crate) fn heading(mut self, text: &'static str) -> Self {
        self.lines.push(Line::default());
        self.lines.push(Line::from(text).bold());
        self
    }

    pub(crate) fn instruction(mut self, body: &str, focus: &str) -> Self {
        self.instructions += 1;
        self.lines.push(Line::from(vec![
            // 列表缩进一列，用不换行空格将编号和正文保持在同一行
            format!(" {}\u{a0}\u{a0}", self.instructions).cyan(),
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

    fn open(&self, action: &Line) -> Result<Option<DefaultTerminal>> {
        let (width, height) = terminal::size().unwrap_or_default();
        if !ansi() || width < 40 || height < 18 {
            self.plain(action)?;
            return Ok(None);
        }
        let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        terminal.backend_mut().clear()?;
        Ok(Some(terminal))
    }

    fn draw(&self, action: Line, input: bool) -> Result<()> {
        if let Some(mut terminal) = self.open(&action)? {
            terminal.draw(|frame| self.render(frame, &action, input.then_some("")))?;
        }
        Ok(())
    }

    fn render(&self, frame: &mut Frame, action: &Line, input: Option<&str>) {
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
            Length(u16::from(input.is_some())),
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
                .highlight_style(Style::new().black().on_cyan().bold())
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
        frame.render_widget(
            Paragraph::new(action.clone()).wrap(Wrap { trim: true }),
            keys,
        );
        if let Some(text) = input {
            frame.render_widget("❯ ".cyan(), prompt);
            // 保留光标所在列，超长时由 Ratatui 从左侧裁剪完整字素
            let field = Rect::new(prompt.x + 2, prompt.y, prompt.width.saturating_sub(3), 1);
            let mut line = Line::raw(text);
            let width = line.width();
            if width > usize::from(field.width) {
                line = line.right_aligned();
            }
            frame.render_widget(line, field);
            let offset = width.min(usize::from(field.width)) as u16;
            frame.set_cursor_position((field.x + offset, field.y));
        }
        if std::env::var_os("NO_COLOR").is_some_and(|s| !s.is_empty()) {
            for cell in &mut frame.buffer_mut().content {
                cell.set_style(Style::reset());
            }
        }
    }

    pub(crate) fn visible(&self, action: &str, caption: &str) -> Result<Zeroizing<String>> {
        self.edit(action, caption, false)
    }

    pub(crate) fn masked(&self, action: &str, caption: &str) -> Result<Zeroizing<String>> {
        self.edit(action, &format!("{caption} · 掩码输入"), true)
    }

    fn edit(&self, label: &str, caption: &str, masked: bool) -> Result<Zeroizing<String>> {
        let action = Line::from(vec![
            label.cyan().bold(),
            format!("  {caption}    ").into(),
            "↵ 提交   Ctrl+C 退出".dark_gray(),
        ]);
        let _mode = KeyMode::open()?;
        // 终端的 Flush 不会清空 Crossterm 已经读取的跨行粘贴事件
        while event::poll(Duration::ZERO)? {
            event::read()?;
        }
        let mut terminal = self.open(&action)?;
        let mut line = Zeroizing::new(String::with_capacity(128));
        let mut previous = 0;
        loop {
            // 掩码输入只向绘制层传递圆点
            let dots;
            let text = if masked {
                dots = "•".repeat(
                    Span::raw(line.as_str())
                        .styled_graphemes(Style::default())
                        .count(),
                );
                dots.as_str()
            } else {
                line.as_str()
            };
            if let Some(terminal) = &mut terminal {
                terminal.draw(|frame| self.render(frame, &action, Some(text)))?;
            } else {
                previous = plain_input(text, previous)?;
            }

            match event::read()? {
                Event::Resize(..) => {
                    terminal = self.open(&action)?;
                    previous = 0;
                }
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                    match (key.code, ctrl) {
                        (KeyCode::Char('c' | 'C'), true) => interrupt(libc::SIGINT),
                        (KeyCode::Char('d'), true) if line.is_empty() => bail!("终端已关闭"),
                        (KeyCode::Char('u'), true) => line.clear(),
                        (KeyCode::Char('w'), true) => {
                            let end = line
                                .trim_end()
                                .trim_end_matches(|c: char| !c.is_whitespace())
                                .len();
                            line.truncate(end);
                        }
                        (KeyCode::Backspace, _) | (KeyCode::Char('h'), true) => {
                            let removed = Span::raw(line.as_str())
                                .styled_graphemes(Style::default())
                                .last()
                                .map_or(0, |g| g.symbol.len());
                            let end = line.len() - removed;
                            line.truncate(end);
                        }
                        (KeyCode::Enter, _) => {
                            if line.is_empty() || (!masked && line.trim().is_empty()) {
                                line.clear();
                                continue;
                            }
                            if terminal.is_none() {
                                println!();
                            }
                            return Ok(line);
                        }
                        (KeyCode::Char(c), false) if !c.is_control() => line.push(c),
                        _ => continue,
                    }
                }
                _ => continue,
            }
        }
    }

    // 只有界面上列出的两个按键可以触发操作
    pub(crate) fn choose(
        &self,
        (primary, caption): (char, &str),
        (secondary, label): (char, &str),
    ) -> Result<char> {
        let _mode = KeyMode::open()?;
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
                interrupt(libc::SIGINT);
            }
            match bytes {
                [] | [4] => bail!("终端已关闭"),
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

    pub(crate) fn wait(&self, caption: &str) -> Result<()> {
        self.draw(Line::from(caption).cyan(), false)
    }

    pub(crate) fn finish(&self, action: &str, caption: &str) -> Result<()> {
        self.plain(&Line::from(format!("{action} · {caption}")))
    }
}

// 窄屏和 TERM=dumb 没有 Ratatui 画布，使用回车和空格覆盖旧内容
fn plain_input(mut text: &str, previous: usize) -> io::Result<usize> {
    let limit = match terminal::size() {
        Ok((w, _)) if w > 0 => usize::from(w - 1),
        _ => 79,
    };
    let span = Span::raw(text);
    let mut width = span.width();
    for g in span.styled_graphemes(Style::default()) {
        if width <= limit {
            break;
        }
        width = width.saturating_sub(Span::raw(g.symbol).width());
        text = &text[g.symbol.len()..];
    }
    let padding = " ".repeat(previous.saturating_sub(width));
    let mut out = io::stdout().lock();
    write!(out, "\r{text}{padding}\r{text}")?;
    out.flush()?;
    Ok(width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    #[test]
    fn redraw_clears_wide_characters_and_tracks_the_cursor() -> Result<()> {
        let panel = Panel::new(Mode::Live, Step::Login, "登录 Steam");
        let mut term = Terminal::new(TestBackend::new(40, 18))?;
        let action = Line::raw("账号");
        for (text, columns) in [("测试", 4), ("测", 2), ("", 0), ("test", 4)] {
            term.draw(|frame| panel.render(frame, &action, Some(text)))?;
            let cursor = term.get_cursor_position()?;
            assert_eq!(cursor.x, 2 + columns);
            let row = term.backend().buffer();
            for x in cursor.x..40 {
                assert_eq!(row[(x, cursor.y)].symbol(), " ");
            }
        }
        Ok(())
    }

    #[test]
    fn long_input_keeps_the_tail_and_one_cursor_column() -> Result<()> {
        let panel = Panel::new(Mode::Live, Step::Login, "登录 Steam");
        let mut term = Terminal::new(TestBackend::new(40, 18))?;
        let text = format!("{}尾", "a".repeat(60));
        term.draw(|frame| panel.render(frame, &Line::raw("账号"), Some(&text)))?;
        let cursor = term.get_cursor_position()?;
        assert_eq!(cursor.x, 39);
        assert_eq!(term.backend().buffer()[(37, cursor.y)].symbol(), "尾");
        Ok(())
    }
}
