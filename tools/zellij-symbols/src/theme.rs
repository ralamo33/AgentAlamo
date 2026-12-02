#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Keyword,
    TypeName,
    Fn,
    Const,
    Field,
    Modifier,
    Punct,
    Sig,
    Doc,
    Line,
    Count,
    Dir,
    Accent,
    Warn,
}

pub type Span = (Role, String);

pub type Rgb = (u8, u8, u8);

pub const BASE: Rgb = (30, 30, 46);
pub const PANEL: Rgb = (24, 24, 37);
pub const SELECTED: Rgb = (69, 71, 90);
pub const SELECTED_DIM: Rgb = (49, 50, 68);
pub const ACCENT: Rgb = (203, 166, 247);
pub const TEXT: Rgb = (205, 214, 244);
pub const MUTED: Rgb = (108, 112, 134);

pub fn color(role: Role) -> Rgb {
    match role {
        Role::Keyword => (203, 166, 247),
        Role::TypeName => (249, 226, 175),
        Role::Fn => (137, 180, 250),
        Role::Const => (250, 179, 135),
        Role::Field => (148, 226, 213),
        Role::Modifier => (243, 139, 168),
        Role::Punct => (127, 132, 156),
        Role::Sig => (166, 173, 200),
        Role::Doc => (166, 227, 161),
        Role::Line => (88, 91, 112),
        Role::Count => (116, 199, 236),
        Role::Dir => (137, 180, 250),
        Role::Accent => (180, 190, 254),
        Role::Warn => (243, 139, 168),
    }
}

pub fn file_color(name: &str) -> Rgb {
    if name.ends_with(".d.ts") {
        (127, 132, 156)
    } else if name.ends_with(".tsx") {
        (148, 226, 213)
    } else if name.ends_with(".ts") {
        (137, 180, 250)
    } else {
        TEXT
    }
}

fn fg(c: Rgb) -> String {
    format!("\x1b[38;2;{};{};{}m", c.0, c.1, c.2)
}

fn bg(c: Rgb) -> String {
    format!("\x1b[48;2;{};{};{}m", c.0, c.1, c.2)
}

pub fn goto(x: usize, y: usize) -> String {
    format!("\x1b[{};{}H", y + 1, x + 1)
}

pub fn paint(spans: &[(Rgb, bool, String)], width: usize, background: Rgb) -> String {
    let mut out = bg(background);
    let mut used = 0;
    for (color, bold, text) in spans {
        if used >= width {
            break;
        }
        let take: String = text.chars().take(width - used).collect();
        used += take.chars().count();
        out.push_str(&fg(*color));
        out.push_str(if *bold { "\x1b[1m" } else { "\x1b[22m" });
        out.push_str(&take);
    }
    if used < width {
        out.push_str(&" ".repeat(width - used));
    }
    out.push_str("\x1b[0m");
    out
}
