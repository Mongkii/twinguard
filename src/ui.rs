use anyhow::{ensure, Result};
use std::io::{self, IsTerminal, Read, Write};
use zeroize::Zeroizing;

const BASE: u8 = 234;
const BAND: u8 = 235;
const LINE: u8 = 240;
const DIM: u8 = 247;
const INK: u8 = 253;
const WHITE: u8 = 255;
const BLACK: u8 = 233;
const VIOLET: u8 = 147;
const NOTE: u8 = 236;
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

#[derive(Clone, Copy, PartialEq)]
enum Prompt<'a> {
    Text,
    Masked,
    Choice(char, &'a str),
    Wait,
    Finish,
}

// 仅在选择操作时逐键读取，离开当前界面前恢复原有终端设置
struct KeyMode(libc::termios);

impl KeyMode {
    fn open() -> io::Result<Self> {
        let mut saved = std::mem::MaybeUninit::uninit();
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, saved.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let saved = unsafe { saved.assume_init() };
        let mut raw = saved;
        raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ECHONL | libc::ISIG | libc::IEXTEN);
        raw.c_cc[libc::VMIN] = 1;
        raw.c_cc[libc::VTIME] = 0;
        // 清除上一页残留的按键，避免回车连按跨页确认
        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(saved))
    }
}

impl Drop for KeyMode {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &self.0);
        }
    }
}

pub(crate) struct Panel {
    step: Step,
    mode: Mode,
    title: String,
    lines: Vec<Row>,
    instructions: usize,
    note: Option<(Tone, String, String)>,
}

#[derive(Clone)]
struct Span(String, u8, bool, Option<u8>);
type Row = Vec<Span>;

fn text(s: &str, fg: u8) -> Span {
    Span(s.to_owned(), fg, false, None)
}

fn strong(s: &str, fg: u8) -> Span {
    Span(s.to_owned(), fg, true, None)
}

fn badge(s: &str, bg: u8) -> Span {
    Span(format!(" {s} "), BLACK, true, Some(bg))
}

// 界面只使用固定符号、中文和可见 ASCII 登录名
fn cells(c: char) -> usize {
    match c {
        '\u{2e80}'..='\u{9fff}' | '\u{ff01}'..='\u{ff60}' => 2,
        _ => 1,
    }
}

fn width(s: &str) -> usize {
    s.chars().map(cells).sum()
}

fn length(row: &[Span]) -> usize {
    row.iter().map(|s| width(&s.0)).sum()
}

fn align(mut left: Row, right: Row, max: usize) -> Row {
    let used = length(&left) + length(&right);
    if used < max {
        left.push(text(&" ".repeat(max - used), INK));
        left.extend(right);
    }
    left
}

fn dimensions() -> (usize, usize) {
    let mut ws = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // TIOCGWINSZ 只写入指定的 winsize 结构
    if unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) } == 0
        && ws.ws_col > 0
        && ws.ws_row > 0
    {
        return (ws.ws_col as usize, ws.ws_row as usize);
    }
    (80, 24)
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
            "如已选择持久化登录，请撤销本次 TwinGuard Mac 授权。\n"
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

impl Panel {
    pub(crate) fn new(mode: Mode, step: Step, title: &str) -> Self {
        Self {
            mode,
            step,
            title: title.into(),
            lines: Vec::new(),
            instructions: 0,
            note: None,
        }
    }

    fn detail(mut self, icon: Span, label: &str, value: Span) -> Self {
        let gap = " ".repeat(16usize.saturating_sub(width(label)).max(1));
        self.lines
            .push(vec![icon, text(&format!("{label}{gap}"), DIM), value]);
        self
    }

    pub(crate) fn field(self, label: &str, value: &str) -> Self {
        self.detail(strong("›  ", VIOLET), label, strong(value, WHITE))
    }

    pub(crate) fn ok(self, label: &str, value: &str) -> Self {
        self.detail(
            strong("✓  ", Tone::Good as u8),
            label,
            text(value, Tone::Good as u8),
        )
    }

    pub(crate) fn instruction(mut self, body: &str, focus: &str) -> Self {
        self.instructions += 1;
        self.lines.push(vec![
            strong(&format!("{:02}  ", self.instructions), Tone::Info as u8),
            text(body, INK),
            strong(focus, WHITE),
        ]);
        self
    }

    pub(crate) fn note(mut self, tone: Tone, head: &str, hint: &str) -> Self {
        self.note = Some((tone, head.into(), hint.into()));
        self
    }

    fn rail(&self, size: usize) -> Row {
        let step = self.step as usize;
        if size < 56 {
            return align(
                vec![strong(&format!("● {}", STEPS[step]), Tone::Info as u8)],
                vec![
                    text(&"━".repeat(step + 1), Tone::Info as u8),
                    text(&"─".repeat(4 - step), LINE),
                ],
                size,
            );
        }
        let labels: Row = STEPS
            .iter()
            .enumerate()
            .map(|(i, label)| match i.cmp(&step) {
                std::cmp::Ordering::Less => text(&format!("✓ {label}"), Tone::Good as u8),
                std::cmp::Ordering::Equal => {
                    strong(&format!("{} {label}", i + 1), Tone::Info as u8)
                }
                std::cmp::Ordering::Greater => text(&format!("{} {label}", i + 1), DIM),
            })
            .collect();
        let gap = size - length(&labels);
        let mut row = Vec::new();
        for (i, label) in labels.into_iter().enumerate() {
            if i > 0 {
                let n = gap / 4 + usize::from(i <= gap % 4);
                row.push(text(
                    &format!(" {} ", "─".repeat(n - 2)),
                    if i <= step { Tone::Good as u8 } else { LINE },
                ));
            }
            row.push(label);
        }
        row
    }

    fn draw(&self, action: &str, caption: &str, prompt: Prompt<'_>) -> Result<()> {
        let input = matches!(prompt, Prompt::Text | Prompt::Masked | Prompt::Choice(..));
        let active = prompt != Prompt::Finish;
        let (cols, height) = dimensions();
        let size = cols.clamp(30, 88) - 8;
        let mut rows = Vec::new();
        let mut add = |row: Row, bg: u8| {
            let mut line = Vec::new();
            let mut used = 0;
            for Span(s, fg, bold, fill) in row {
                let mut chunk = String::new();
                for c in s.chars() {
                    if used + cells(c) > size {
                        line.push(Span(std::mem::take(&mut chunk), fg, bold, fill));
                        rows.push((std::mem::take(&mut line), bg));
                        used = 0;
                    }
                    chunk.push(c);
                    used += cells(c);
                }
                line.push(Span(chunk, fg, bold, fill));
            }
            rows.push((line, bg));
        };
        let mut brand = vec![
            strong("▰", 80),
            strong("▰  ", VIOLET),
            strong("TwinGuard", WHITE),
        ];
        if size >= 52 {
            brand.push(text("  /  Steam Guard", DIM));
        }
        let (tag, desc, accent) = match self.mode {
            Mode::Live => ("LIVE", "正式", Tone::Warn as u8),
            Mode::Demo => ("DEMO", "扫码演练", VIOLET),
        };
        let mut mode = vec![badge(tag, accent)];
        if size >= 36 {
            mode.push(text(&format!("  {desc}"), accent));
        }
        let compact = height < 23 || size < 56;
        add(align(brand, mode, size), BAND);
        if !compact {
            add(vec![], BASE);
        }
        if self.mode == Mode::Demo {
            add(
                vec![strong("公开测试码  ──  1Password", Tone::Info as u8)],
                BASE,
            );
        } else {
            add(self.rail(size), BASE);
        }
        if !compact {
            add(vec![], BASE);
        }
        let rule = "─".repeat(size);
        add(vec![text(&rule, LINE)], BASE);
        if !compact {
            add(vec![], BASE);
        }
        let title_color = if matches!(self.step, Step::Done) {
            Tone::Good as u8
        } else {
            WHITE
        };
        add(
            align(
                vec![strong(&self.title, title_color)],
                if self.mode == Mode::Demo {
                    vec![]
                } else {
                    vec![
                        strong(&format!("0{} ", self.step as usize + 1), Tone::Info as u8),
                        text("/ 05", DIM),
                    ]
                },
                size,
            ),
            BASE,
        );
        add(vec![], BASE);
        for row in &self.lines {
            add(row.clone(), BASE);
        }
        if let Some((tone, head, hint)) = &self.note {
            add(vec![], BASE);
            let icon = match tone {
                Tone::Info => "i",
                Tone::Good => "✓",
                _ => "!",
            };
            for (prefix, s, bold) in [
                (format!("┃ {icon}  "), head, true),
                ("┃    ".into(), hint, false),
            ] {
                let mut line = String::new();
                let mut count = 0;
                let mut lead = prefix.as_str();
                for c in s.chars() {
                    if count + cells(c) > size - 5 {
                        add(
                            vec![
                                strong(lead, *tone as u8),
                                Span(
                                    std::mem::take(&mut line),
                                    if bold { *tone as u8 } else { INK },
                                    bold,
                                    None,
                                ),
                            ],
                            NOTE,
                        );
                        lead = "┃    ";
                        count = 0;
                    }
                    line.push(c);
                    count += cells(c);
                }
                if !line.is_empty() {
                    add(
                        vec![
                            strong(lead, *tone as u8),
                            Span(line, if bold { *tone as u8 } else { INK }, bold, None),
                        ],
                        NOTE,
                    );
                }
            }
        }
        add(vec![], BASE);
        let accent = if matches!(self.note, Some((Tone::Error, ..))) {
            Tone::Error as u8
        } else {
            80
        };
        let mut cta = vec![
            badge(action, accent),
            strong(&format!("  {caption}"), WHITE),
        ];
        match prompt {
            Prompt::Choice(key, label) => {
                let other = vec![
                    badge(&key.to_string(), VIOLET),
                    strong(&format!("  {label}"), WHITE),
                ];
                if length(&cta) + length(&other) + 4 > size {
                    add(cta, BASE);
                    cta = other;
                } else {
                    cta.push(text("    ", DIM));
                    cta.extend(other);
                }
            }
            Prompt::Text | Prompt::Masked => {
                let hint = if prompt == Prompt::Masked {
                    "••• 掩码输入"
                } else {
                    "↵ 回车"
                };
                cta = align(cta, vec![text(hint, DIM)], size);
            }
            _ => {}
        }
        add(cta, BASE);
        if !compact {
            add(vec![], BASE);
        }
        add(vec![text(&rule, LINE)], BASE);
        if input {
            let mut footer = if matches!(prompt, Prompt::Choice(..)) {
                vec![text("按键即生效", DIM)]
            } else {
                vec![strong("↵ ", VIOLET), text("提交", DIM)]
            };
            footer.extend([strong("   Ctrl+C ", VIOLET), text("退出", DIM)]);
            if self.mode != Mode::Live && size >= length(&footer) + 21 {
                footer.push(strong("   请勿使用真实凭据", VIOLET));
            }
            add(footer, BAND);
        }
        // 小窗口优先保留步骤内容、风险提示和输入行
        if active && rows.len() + 2 > height {
            rows.retain(|(row, _)| !row.is_empty());
        }
        let color = ansi() && std::env::var_os("NO_COLOR").is_none_or(|s| s.is_empty());
        let mut frame = String::new();
        let margin = " ".repeat(cols.saturating_sub(size + 6) / 2);
        if active && ansi() {
            frame.push_str("\x1b[H\x1b[2J");
            frame.push_str(&"\n".repeat((height.saturating_sub(rows.len() + 2) / 2).min(2)));
        }
        for (mut row, bg) in rows {
            let pad = size - length(&row);
            frame.push_str(&margin);
            row.insert(0, text("   ", INK));
            row.push(text(&" ".repeat(pad + 3), INK));
            for Span(s, fg, bold, fill) in row {
                if color {
                    use std::fmt::Write;
                    write!(
                        frame,
                        "\x1b[0;{};38;5;{};48;5;{}m{}\x1b[0m",
                        if bold { 1 } else { 22 },
                        fg,
                        fill.unwrap_or(bg),
                        s
                    )
                    .unwrap();
                } else {
                    frame.push_str(&s);
                }
            }
            frame.push('\n');
        }
        if input {
            frame.push_str(&margin);
            frame.push_str(if color {
                "   \x1b[1;38;5;80m❯\x1b[0m "
            } else {
                "   > "
            });
        }
        let mut out = io::stdout().lock();
        out.write_all(frame.as_bytes())?;
        out.flush()?;
        Ok(())
    }

    pub(crate) fn ask(&self, action: &str, caption: &str) -> Result<String> {
        loop {
            let line = self.visible_or_empty(action, caption)?;
            if !line.trim().is_empty() {
                return Ok(line.trim().to_owned());
            }
        }
    }

    pub(crate) fn visible_or_empty(
        &self,
        action: &str,
        caption: &str,
    ) -> Result<Zeroizing<String>> {
        self.draw(action, caption, Prompt::Text)?;
        let mut line = Zeroizing::new(String::new());
        ensure!(io::stdin().read_line(&mut line)? > 0, "终端已关闭");
        let len = line.trim_end_matches(['\r', '\n']).len();
        line.truncate(len);
        Ok(line)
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
        self.draw(&action, caption, Prompt::Choice(secondary, label))?;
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
            self.draw(action, caption, Prompt::Masked)?;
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
        self.draw("···", caption, Prompt::Wait)
    }

    pub(crate) fn finish(&self, action: &str, caption: &str) -> Result<()> {
        self.draw(action, caption, Prompt::Finish)
    }
}
