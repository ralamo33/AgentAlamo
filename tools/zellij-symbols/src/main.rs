mod python;
mod refs;
mod scan;
mod state;
mod symbols;
mod theme;
mod tree;

use state::{Action, Explorer, Focus, Permission};
use theme::{color, file_color, goto, paint, Rgb, Role, ACCENT, BASE, MUTED, PANEL, SELECTED, SELECTED_DIM};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;
use zellij_tile::prelude::*;

const TICK_BUDGET: Duration = Duration::from_millis(40);
const TICK_DELAY: f64 = 0.01;
const WIDE_COLS: usize = 90;

struct State {
    explorer: Explorer,
}

impl Default for State {
    fn default() -> Self {
        Self {
            explorer: Explorer::new(PathBuf::from("/host")),
        }
    }
}

register_plugin!(State);

struct Pane {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
}

type Seg = (Rgb, bool, String);

fn draw_list(items: Vec<(usize, Vec<Seg>)>, cursor: usize, focused: bool, pane: &Pane, base: Rgb) {
    let start = cursor
        .saturating_sub(pane.height / 2)
        .min(items.len().saturating_sub(pane.height));
    let shown = items.len().saturating_sub(start).min(pane.height);
    for (i, (depth, segs)) in items.into_iter().enumerate().skip(start).take(pane.height) {
        let selected = i == cursor;
        let background = match (selected, focused) {
            (true, true) => SELECTED,
            (true, false) => SELECTED_DIM,
            _ => base,
        };
        let bar = if selected && focused { "▌" } else { " " };
        let mut line: Vec<Seg> = vec![(ACCENT, true, bar.to_string())];
        let guides: String = (0..depth).map(|_| "│ ").collect();
        line.push((color(Role::Line), false, guides));
        line.extend(segs);
        print!("{}{}", goto(pane.x, pane.y + i - start), paint(&line, pane.width, background));
    }
    for row in shown..pane.height {
        print!("{}{}", goto(pane.x, pane.y + row), paint(&[], pane.width, base));
    }
}

fn spans_to_segs(spans: &[(Role, String)]) -> Vec<Seg> {
    spans
        .iter()
        .map(|(role, text)| (color(*role), matches!(role, Role::Keyword), text.clone()))
        .collect()
}

fn chip(key: &str, label: &str) -> Vec<Seg> {
    vec![
        (color(Role::Keyword), true, key.to_string()),
        (MUTED, false, format!(" {label}   ")),
    ]
}

fn filter_action(key: &KeyWithModifier) -> Option<Action> {
    let plain = key.key_modifiers.iter().all(|m| *m == KeyModifier::Shift);
    match key.bare_key {
        BareKey::Esc => Some(Action::FilterCancel),
        BareKey::Enter => Some(Action::FilterAccept),
        BareKey::Backspace => Some(Action::FilterBackspace),
        BareKey::Up => Some(Action::Up),
        BareKey::Down => Some(Action::Down),
        BareKey::Char(c) if plain => Some(Action::FilterChar(c)),
        _ => None,
    }
}

fn key_action(key: &KeyWithModifier) -> Option<Action> {
    if !key.key_modifiers.is_empty() {
        return None;
    }
    match key.bare_key {
        BareKey::Up | BareKey::Char('k') => Some(Action::Up),
        BareKey::Down | BareKey::Char('j') => Some(Action::Down),
        BareKey::Left | BareKey::Char('h') => Some(Action::Left),
        BareKey::Right | BareKey::Char('l') => Some(Action::Right),
        BareKey::Enter => Some(Action::Enter),
        BareKey::Tab => Some(Action::Tab),
        BareKey::Char('e') => Some(Action::ExpandAll),
        BareKey::Char('c') => Some(Action::CollapseAll),
        BareKey::Char('a') => Some(Action::ToggleAll),
        BareKey::Char('r') => Some(Action::Refs),
        BareKey::Char('o') => Some(Action::Open),
        BareKey::Char('/') => Some(Action::StartFilter),
        BareKey::Char('f') => Some(Action::StartPathFilter),
        BareKey::Esc => Some(Action::FilterCancel),
        _ => None,
    }
}

impl ZellijPlugin for State {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        let relative = configuration
            .get("root")
            .map(|r| r.trim_start_matches('/'))
            .unwrap_or("");
        self.explorer = Explorer::new(PathBuf::from("/host").join(relative));
        request_permission(&[
            PermissionType::ReadApplicationState,
            PermissionType::RunCommands,
        ]);
        subscribe(&[
            EventType::PermissionRequestResult,
            EventType::Key,
            EventType::Timer,
        ]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::PermissionRequestResult(PermissionStatus::Granted) => {
                self.explorer.permission = Permission::Granted;
                self.explorer.start_scan();
                set_timeout(TICK_DELAY);
                true
            }
            Event::PermissionRequestResult(PermissionStatus::Denied) => {
                self.explorer.permission = Permission::Denied;
                true
            }
            Event::Timer(_) => {
                if self.explorer.scan_step(TICK_BUDGET) {
                    set_timeout(TICK_DELAY);
                } else if let Some(elapsed) = self.explorer.scan_elapsed {
                    eprintln!("zellij-symbols: scan finished in {elapsed:?}");
                }
                true
            }
            Event::Key(key) => {
                let action = if self.explorer.filtering {
                    filter_action(&key)
                } else {
                    key_action(&key)
                };
                let Some(action) = action else {
                    return false;
                };
                self.explorer.apply(action);
                if let Some((path, line)) = self.explorer.pending_open.take() {
                    let mut command = CommandToRun::new("hx");
                    command.args = vec![format!("{path}:{line}")];
                    command.cwd = self
                        .explorer
                        .root
                        .strip_prefix("/host")
                        .ok()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(PathBuf::from);
                    open_command_pane_floating(command, None, BTreeMap::new());
                }
                true
            }
            _ => false,
        }
    }

    fn render(&mut self, rows: usize, cols: usize) {
        let e = &self.explorer;
        for y in 0..rows {
            print!("{}{}", goto(0, y), paint(&[], cols, BASE));
        }
        if e.permission == Permission::Denied {
            let msg = "Permission denied: zellij-symbols needs ReadApplicationState and RunCommands. Close this pane and relaunch it, answering y at the prompt.";
            print!("{}{}", goto(0, 0), paint(&[(color(Role::Warn), true, msg.to_string())], cols, BASE));
            return;
        }
        if e.permission == Permission::Pending {
            let msg = "Waiting for permission. Press y to grant ReadApplicationState and RunCommands.";
            print!("{}{}", goto(0, 0), paint(&[(color(Role::Accent), false, msg.to_string())], cols, BASE));
            return;
        }
        let status = match (&e.scanner, e.scan_elapsed) {
            (Some(s), None) => format!("scanning {}/{} files", s.files_parsed, s.files_seen),
            (Some(s), Some(t)) => format!(
                "{} files in {:.2}s{}",
                s.files_parsed,
                t.as_secs_f64(),
                if s.unreadable > 0 {
                    format!(", {} unreadable", s.unreadable)
                } else {
                    String::new()
                }
            ),
            _ => String::new(),
        };
        let mut head: Vec<Seg> = vec![
            (ACCENT, true, " ◆ ".to_string()),
            (color(Role::Accent), true, e.root.display().to_string()),
        ];
        if e.filtering || !e.filter.is_empty() {
            let cursor = if e.filtering { "▏" } else { "" };
            head.push((color(Role::Const), true, format!("   {}{}{cursor}", if e.path_only { "f/" } else { "/" }, e.filter)));
        }
        let used: usize = head.iter().map(|(_, _, t)| t.chars().count()).sum();
        let gap = cols.saturating_sub(used + status.chars().count() + 1);
        head.push((MUTED, false, " ".repeat(gap)));
        head.push((color(Role::Count), false, status));
        print!("{}{}", goto(0, 0), paint(&head, cols, PANEL));

        let (mode, top, bottom): (&str, &[(&str, &str)], &[(&str, &str)]) = if e.filtering {
            (
                if e.path_only { " FILE SEARCH " } else { " SYMBOL SEARCH " },
                &[("type", "query"), ("⌫", "delete"), ("↑↓", "move through results")],
                &[("⏎", "accept"), ("esc", "clear search")],
            )
        } else if e.refs_view.is_some() {
            (
                " IMPORTED BY ",
                &[("↑↓", "move")],
                &[("r", "back to symbols"), ("←", "back to symbols")],
            )
        } else if e.focus == Focus::Tree {
            (
                " FOLDERS ",
                &[
                    ("↑↓", "move"),
                    ("→", "expand / enter"),
                    ("←", "collapse / parent"),
                    ("⏎", "toggle / open file"),
                    ("o", "open in helix"),
                ],
                &[
                    ("e", "expand all"),
                    ("c", "collapse all"),
                    ("a", "all / exported only"),
                    ("tab", "symbols pane"),
                    ("/", "search symbols"),
                    ("f", "search files"),
                    ("esc", "clear search"),
                ],
            )
        } else {
            (
                " SYMBOLS ",
                &[
                    ("↑↓", "move"),
                    ("→", "expand"),
                    ("⏎", "fold / open at line"),
                    ("o", "open at line in helix"),
                    ("r", "imported by"),
                ],
                &[
                    ("←", "back to folders"),
                    ("a", "all / exported only"),
                    ("e", "expand all"),
                    ("c", "collapse all"),
                    ("tab", "folders pane"),
                    ("/", "search symbols"),
                    ("f", "search files"),
                ],
            )
        };
        let badge = mode.chars().count();
        let mut first: Vec<Seg> = vec![(MUTED, false, "  ".to_string())];
        for (key, label) in top {
            first.extend(chip(key, label));
        }
        let mut second: Vec<Seg> = vec![(MUTED, false, "  ".to_string())];
        for (key, label) in bottom {
            second.extend(chip(key, label));
        }
        let row = rows.saturating_sub(2);
        print!("{}{}", goto(0, row), paint(&[(BASE, true, mode.to_string())], badge, ACCENT));
        print!("{}{}", goto(badge, row), paint(&first, cols.saturating_sub(badge), PANEL));
        print!("{}{}", goto(0, row + 1), paint(&[], badge, PANEL));
        print!("{}{}", goto(badge, row + 1), paint(&second, cols.saturating_sub(badge), PANEL));

        let body = rows.saturating_sub(3);
        let (tree_pane, detail_head, detail_pane) = if cols >= WIDE_COLS {
            let tree_width = (cols * 2 / 5).max(30);
            let x = tree_width + 1;
            for y in 1..=body {
                print!("{}{}", goto(tree_width, y), paint(&[(color(Role::Line), false, "│".to_string())], 1, BASE));
            }
            (
                Pane { x: 0, y: 1, width: tree_width, height: body },
                (x, 1),
                Pane { x, y: 2, width: cols.saturating_sub(x), height: body.saturating_sub(1) },
            )
        } else {
            let top = body / 2;
            (
                Pane { x: 0, y: 1, width: cols, height: top },
                (0, 1 + top),
                Pane { x: 0, y: 2 + top, width: cols, height: body.saturating_sub(top + 1) },
            )
        };

        let tree_rows = e.rows();
        if tree_rows.is_empty() {
            let message = if e.scanning() {
                "Scanning..."
            } else if e.filter.is_empty() {
                "No TypeScript files found"
            } else {
                "No matches"
            };
            print!("{}{}", goto(1, 1), paint(&[(MUTED, false, message.to_string())], cols.saturating_sub(1), BASE));
            return;
        }
        let cursor = e.selected_index(&tree_rows);
        let items = tree_rows
            .iter()
            .map(|r| {
                let segs: Vec<Seg> = if r.is_dir {
                    let marker = if r.expanded { "▾ " } else { "▸ " };
                    vec![
                        (color(Role::Punct), false, marker.to_string()),
                        (color(Role::Dir), true, r.name.clone()),
                        (MUTED, false, "/".to_string()),
                        (color(Role::Count), false, format!(" {}", r.file_count)),
                    ]
                } else {
                    vec![
                        (color(Role::Line), false, "· ".to_string()),
                        (file_color(&r.name), false, r.name.clone()),
                    ]
                };
                (r.depth, segs)
            })
            .collect();
        draw_list(items, cursor, e.focus == Focus::Tree, &tree_pane, PANEL);

        let selected = &tree_rows[cursor];
        let (head, detail_items) = if selected.is_dir {
            (
                vec![(color(Role::Dir), true, format!(" {}/", selected.path))],
                Vec::new(),
            )
        } else {
            let errors = e.tree.file(&selected.path).map_or(0, |f| f.parse_errors);
            let detail = e.detail_rows();
            let mut head: Vec<Seg> = if let Some((_, symbol, _)) = &e.refs_view {
                vec![
                    (color(Role::Accent), true, format!(" {symbol}")),
                    (color(Role::Count), false, format!("  imported by {} files", detail.len())),
                ]
            } else {
                vec![
                    (color(Role::Accent), true, format!(" {}", selected.path)),
                    (
                        color(Role::Count),
                        false,
                        format!(
                            "  {} {}",
                            detail.iter().filter(|r| !r.is_member).count(),
                            if e.show_all { "symbols (all)" } else { "exported" }
                        ),
                    ),
                ]
            };
            if errors > 0 {
                head.push((color(Role::Warn), false, format!("  {errors} parse errors")));
            }
            (
                head,
                detail
                    .into_iter()
                    .map(|r| (r.depth, spans_to_segs(&r.spans)))
                    .collect(),
            )
        };
        print!(
            "{}{}",
            goto(detail_head.0, detail_head.1),
            paint(&head, cols.saturating_sub(detail_head.0), PANEL)
        );
        draw_list(
            detail_items,
            e.detail_cursor,
            e.focus == Focus::Detail,
            &detail_pane,
            BASE,
        );
    }
}
