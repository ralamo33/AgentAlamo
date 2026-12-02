use crate::refs::{self, Uses};
use crate::scan::Scanner;
use crate::symbols::{MemberKind, Symbol, SymbolKind};
use crate::theme::{Role, Span};
use crate::tree::{FileEntry, Tree, TreeRow};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Tree,
    Detail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Tab,
    ExpandAll,
    CollapseAll,
    ToggleAll,
    Refs,
    Open,
    StartFilter,
    StartPathFilter,
    FilterChar(char),
    FilterBackspace,
    FilterAccept,
    FilterCancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Pending,
    Granted,
    Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailRow {
    pub depth: usize,
    pub text: String,
    pub spans: Vec<Span>,
    pub line: usize,
    pub symbol_key: String,
    pub is_member: bool,
    pub collapsible: bool,
    pub collapsed: bool,
}

pub struct Explorer {
    pub root: PathBuf,
    pub tree: Tree,
    pub expanded: HashSet<String>,
    pub collapsed: HashSet<String>,
    pub filter_closed: HashSet<String>,
    pub show_all: bool,
    pub uses: Uses,
    pub uses_ready: bool,
    pub refs_view: Option<(String, String, usize)>,
    pub selected_path: Option<String>,
    pub detail_cursor: usize,
    pub focus: Focus,
    pub permission: Permission,
    pub scanner: Option<Scanner>,
    pub scan_started: Option<Instant>,
    pub scan_elapsed: Option<Duration>,
    pub filter: String,
    pub filtering: bool,
    pub path_only: bool,
    pub expand_all: bool,
    pub pending_open: Option<(String, usize)>,
}

fn finish(mut spans: Vec<Span>, line: usize, doc: &Option<String>) -> (String, Vec<Span>) {
    spans.push((Role::Line, format!(" :{line}")));
    if let Some(doc) = doc {
        spans.push((Role::Doc, format!(" - {doc}")));
    }
    let text = spans.iter().map(|(_, t)| t.as_str()).collect();
    (text, spans)
}

fn hit(text: &str, needle: &str) -> bool {
    text.to_lowercase().contains(needle)
}

fn symbol_hit(symbol: &Symbol, needle: &str) -> bool {
    hit(&symbol.name, needle) || symbol.members.iter().any(|m| hit(&m.name, needle))
}

pub fn file_hit(path: &str, entry: &FileEntry, needle: &str, path_only: bool, show_all: bool) -> bool {
    needle.is_empty()
        || hit(path, needle)
        || (!path_only
            && entry
                .symbols
                .iter()
                .any(|s| (show_all || s.exported) && symbol_hit(s, needle)))
}

fn symbol_row(
    path: &str,
    symbol: &Symbol,
    collapsed: &HashSet<String>,
    uses: Option<usize>,
) -> DetailRow {
    let key = format!("{path}#{}", symbol.name);
    let collapsible = matches!(symbol.kind, SymbolKind::Class | SymbolKind::Interface)
        || (matches!(symbol.kind, SymbolKind::Type | SymbolKind::Enum) && !symbol.members.is_empty());
    let is_collapsed = collapsible && collapsed.contains(&key);
    let local = if symbol.exported { "" } else { "local " };
    let default = if symbol.is_default && symbol.name != "default" {
        format!("{local}default ")
    } else {
        local.to_string()
    };
    let asyncp = if symbol.is_async { "async " } else { "" };
    let mut spans: Vec<Span> = Vec::new();
    match symbol.kind {
        SymbolKind::Class | SymbolKind::Interface | SymbolKind::Type | SymbolKind::Enum
            if collapsible =>
        {
            let word = match symbol.kind {
                SymbolKind::Class => "class",
                SymbolKind::Interface => "interface",
                SymbolKind::Enum => "enum",
                _ => "type",
            };
            let marker = if is_collapsed { "▸ " } else { "▾ " };
            spans.push((Role::Punct, marker.into()));
            spans.push((Role::Modifier, default.clone()));
            spans.push((Role::Keyword, format!("{word} ")));
            spans.push((Role::TypeName, symbol.name.clone()));
            if let Some(extends) = &symbol.extends {
                spans.push((Role::Keyword, " extends ".into()));
                spans.push((Role::TypeName, extends.clone()));
            }
            if !symbol.implements.is_empty() {
                spans.push((Role::Keyword, " implements ".into()));
                spans.push((Role::TypeName, symbol.implements.join(", ")));
            }
            if !symbol.signature.is_empty() {
                spans.push((Role::Punct, " = ".into()));
                spans.push((Role::Sig, symbol.signature.clone()));
            }
            spans.push((Role::Count, format!(" ({})", symbol.members.len())));
        }
        SymbolKind::Function => {
            spans.push((Role::Modifier, format!("{default}{asyncp}")));
            spans.push((Role::Keyword, "fn ".into()));
            spans.push((Role::Fn, symbol.name.clone()));
            spans.push((Role::Sig, symbol.signature.clone()));
        }
        SymbolKind::Class | SymbolKind::Interface => {}
        SymbolKind::Type | SymbolKind::Enum => {
            let word = if symbol.kind == SymbolKind::Type {
                "type "
            } else {
                "enum "
            };
            spans.push((Role::Modifier, default.clone()));
            spans.push((Role::Keyword, word.into()));
            spans.push((Role::TypeName, symbol.name.clone()));
            if !symbol.signature.is_empty() {
                spans.push((Role::Punct, " = ".into()));
                spans.push((Role::Sig, symbol.signature.clone()));
            }
        }
        SymbolKind::Const => {
            spans.push((Role::Modifier, default.clone()));
            spans.push((Role::Keyword, "const ".into()));
            spans.push((Role::Const, symbol.name.clone()));
            if symbol.signature.starts_with('=') {
                spans.push((Role::Sig, format!(" {}", symbol.signature)));
            } else if !symbol.signature.is_empty() {
                spans.push((Role::Punct, ": ".into()));
                spans.push((Role::Sig, symbol.signature.clone()));
            }
        }
    }
    if let Some(count) = uses {
        let noun = if count == 1 { "file" } else { "files" };
        spans.push((Role::Count, format!("  {count} {noun}")));
    }
    let (text, spans) = finish(spans, symbol.line, &symbol.doc);
    DetailRow {
        depth: 0,
        text,
        spans,
        line: symbol.line,
        symbol_key: key,
        is_member: false,
        collapsible,
        collapsed: is_collapsed,
    }
}

impl Explorer {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            tree: Tree::default(),
            expanded: HashSet::new(),
            collapsed: HashSet::new(),
            filter_closed: HashSet::new(),
            show_all: false,
            uses: Uses::new(),
            uses_ready: false,
            refs_view: None,
            selected_path: None,
            detail_cursor: 0,
            focus: Focus::Tree,
            permission: Permission::Pending,
            scanner: None,
            scan_started: None,
            scan_elapsed: None,
            filter: String::new(),
            filtering: false,
            path_only: false,
            expand_all: false,
            pending_open: None,
        }
    }

    pub fn start_scan(&mut self) {
        self.scanner = Some(Scanner::new(self.root.clone()));
        self.scan_started = Some(Instant::now());
    }

    pub fn scan_step(&mut self, budget: Duration) -> bool {
        let Some(scanner) = self.scanner.as_mut() else {
            return false;
        };
        scanner.step(budget, &mut self.tree);
        if self.expand_all {
            self.expanded.extend(self.tree.dir_paths());
        }
        if scanner.is_done() {
            self.uses = refs::build(&self.tree, &self.root);
            self.uses_ready = true;
            self.scan_elapsed = self.scan_started.map(|s| s.elapsed());
            return false;
        }
        true
    }

    pub fn scanning(&self) -> bool {
        self.scanner.as_ref().is_some_and(|s| !s.is_done())
    }

    pub fn needle(&self) -> String {
        self.filter.to_lowercase()
    }

    pub fn rows(&self) -> Vec<TreeRow> {
        let needle = self.needle();
        if needle.is_empty() {
            return self.tree.rows(&self.expanded, &self.filter_closed, None);
        }
        let keep = |path: &str, entry: &FileEntry| file_hit(path, entry, &needle, self.path_only, self.show_all);
        self.tree.rows(&self.expanded, &self.filter_closed, Some(&keep))
    }

    pub fn selected_index(&self, rows: &[TreeRow]) -> usize {
        self.selected_path
            .as_ref()
            .and_then(|p| rows.iter().position(|r| &r.path == p))
            .unwrap_or(0)
    }

    pub fn selected_row(&self) -> Option<TreeRow> {
        let rows = self.rows();
        let index = self.selected_index(&rows);
        rows.into_iter().nth(index)
    }

    pub fn detail_rows(&self) -> Vec<DetailRow> {
        if let Some((file, symbol, _)) = &self.refs_view {
            return self
                .uses
                .get(file)
                .and_then(|m| m.get(symbol))
                .into_iter()
                .flatten()
                .map(|path| DetailRow {
                    depth: 0,
                    text: path.clone(),
                    spans: vec![(Role::Accent, path.clone())],
                    line: 1,
                    symbol_key: format!("{file}#{symbol}"),
                    is_member: false,
                    collapsible: false,
                    collapsed: false,
                })
                .collect();
        }
        let Some(row) = self.selected_row().filter(|r| !r.is_dir) else {
            return Vec::new();
        };
        let Some(entry) = self.tree.file(&row.path) else {
            return Vec::new();
        };
        let needle = self.needle();
        let path_hit = hit(&row.path, &needle);
        let mut out = Vec::new();
        for symbol in &entry.symbols {
            if !symbol.exported && !self.show_all {
                continue;
            }
            let name_hit = path_hit || hit(&symbol.name, &needle);
            if !name_hit && !symbol_hit(symbol, &needle) {
                continue;
            }
            let uses = (self.uses_ready && symbol.exported).then(|| {
                self.uses
                    .get(&row.path)
                    .and_then(|m| m.get(&symbol.name))
                    .map_or(0, Vec::len)
            });
            let head = symbol_row(&row.path, symbol, &self.collapsed, uses);
            let show_members = head.collapsible && !head.collapsed;
            let key = head.symbol_key.clone();
            out.push(head);
            if !show_members {
                continue;
            }
            for member in &symbol.members {
                if !name_hit && !hit(&member.name, &needle) {
                    continue;
                }
                let stat = if member.is_static { "static " } else { "" };
                let asyncp = if member.is_async { "async " } else { "" };
                let ro = if member.readonly { "readonly " } else { "" };
                let opt = if member.optional { "?" } else { "" };
                let access = member.access;
                let mut spans: Vec<Span> =
                    vec![(Role::Modifier, format!("{access}{stat}{asyncp}"))];
                match member.kind {
                    MemberKind::Method => {
                        spans.push((Role::Fn, member.name.clone()));
                        spans.push((Role::Punct, opt.into()));
                        spans.push((Role::Sig, member.signature.clone()));
                    }
                    MemberKind::Variant => {
                        spans.push((Role::Field, member.name.clone()));
                        if !member.signature.is_empty() {
                            spans.push((Role::Punct, " = ".into()));
                            spans.push((Role::Sig, member.signature.clone()));
                        }
                    }
                    MemberKind::Field | MemberKind::Index => {
                        spans[0] = (Role::Modifier, format!("{access}{stat}{ro}"));
                        spans.push((Role::Field, member.name.clone()));
                        if member.kind == MemberKind::Field {
                            spans.push((Role::Punct, opt.into()));
                        }
                        spans.push((Role::Punct, ": ".into()));
                        spans.push((Role::Sig, member.signature.clone()));
                    }
                }
                let (text, spans) = finish(spans, member.line, &member.doc);
                out.push(DetailRow {
                    depth: 1,
                    text,
                    spans,
                    line: member.line,
                    symbol_key: key.clone(),
                    is_member: true,
                    collapsible: false,
                    collapsed: false,
                });
            }
        }
        out
    }

    fn reselect(&mut self) {
        let rows = self.rows();
        self.detail_cursor = 0;
        self.refs_view = None;
        let kept = self
            .selected_path
            .as_ref()
            .is_some_and(|p| rows.iter().any(|r| &r.path == p));
        if !kept {
            self.selected_path = rows.first().map(|r| r.path.clone());
        }
    }

    fn apply_filter(&mut self, action: Action) -> bool {
        match action {
            Action::StartFilter | Action::StartPathFilter => {
                let path_only = action == Action::StartPathFilter;
                if self.filter.is_empty() || self.path_only != path_only {
                    self.filter.clear();
                    self.filter_closed.clear();
                    self.reselect();
                }
                self.path_only = path_only;
                self.filtering = true;
            }
            Action::FilterChar(c) => {
                self.filter.push(c);
                self.filter_closed.clear();
                self.reselect();
            }
            Action::FilterBackspace => {
                self.filter.pop();
                self.filter_closed.clear();
                self.reselect();
            }
            Action::FilterAccept => self.filtering = false,
            Action::FilterCancel => {
                self.refs_view = None;
                self.filter.clear();
                self.filter_closed.clear();
                self.filtering = false;
                self.path_only = false;
                if let Some(path) = &self.selected_path {
                    let mut dir = String::new();
                    for part in path
                        .split('/')
                        .rev()
                        .skip(1)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                    {
                        if !dir.is_empty() {
                            dir.push('/');
                        }
                        dir.push_str(part);
                        self.expanded.insert(dir.clone());
                    }
                }
            }
            _ => return false,
        }
        true
    }

    pub fn apply(&mut self, action: Action) {
        if self.apply_filter(action) {
            return;
        }
        if action == Action::ToggleAll {
            self.show_all = !self.show_all;
            self.reselect();
            return;
        }
        if action == Action::Tab {
            self.refs_view = None;
            self.focus = match self.focus {
                Focus::Tree => Focus::Detail,
                Focus::Detail => Focus::Tree,
            };
            return;
        }
        match self.focus {
            Focus::Tree => self.apply_tree(action),
            Focus::Detail => self.apply_detail(action),
        }
    }

    fn select(&mut self, path: String) {
        if self.selected_path.as_ref() != Some(&path) {
            self.detail_cursor = 0;
            self.refs_view = None;
        }
        self.selected_path = Some(path);
    }

    fn set_open(&mut self, path: &str, open: bool) {
        if self.filter.is_empty() {
            if open {
                self.expanded.insert(path.to_string());
            } else {
                self.expanded.remove(path);
            }
        } else if open {
            self.filter_closed.remove(path);
        } else {
            self.filter_closed.insert(path.to_string());
        }
    }

    fn apply_tree(&mut self, action: Action) {
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let index = self.selected_index(&rows);
        let row = &rows[index];
        match action {
            Action::Up => self.select(rows[index.saturating_sub(1)].path.clone()),
            Action::Down => self.select(rows[(index + 1).min(rows.len() - 1)].path.clone()),
            Action::Open => {
                if !row.is_dir {
                    self.pending_open = Some((row.path.clone(), 1));
                }
            }
            Action::Right | Action::Enter => {
                if !row.is_dir {
                    self.focus = Focus::Detail;
                } else if !row.expanded {
                    self.set_open(&row.path, true);
                } else if action == Action::Right {
                    if let Some(child) = rows
                        .get(index + 1)
                        .filter(|c| c.parent.as_ref() == Some(&row.path))
                    {
                        self.select(child.path.clone());
                    }
                } else {
                    self.set_open(&row.path, false);
                }
            }
            Action::Left => {
                if row.is_dir && row.expanded {
                    self.set_open(&row.path, false);
                } else if let Some(parent) = row.parent.clone() {
                    self.select(parent);
                }
            }
            Action::ExpandAll => {
                self.expand_all = true;
                self.expanded.extend(self.tree.dir_paths());
            }
            Action::CollapseAll => {
                self.expand_all = false;
                self.expanded.clear();
                if let Some(top) = row.path.split('/').next().map(str::to_string) {
                    self.select(top);
                }
            }
            _ => {}
        }
    }

    fn apply_detail(&mut self, action: Action) {
        let rows = self.detail_rows();
        if let Some((_, _, back)) = self.refs_view.clone() {
            match action {
                Action::Up => self.detail_cursor = self.detail_cursor.saturating_sub(1),
                Action::Down => {
                    self.detail_cursor = (self.detail_cursor + 1).min(rows.len().saturating_sub(1))
                }
                Action::Refs | Action::Left => {
                    self.refs_view = None;
                    self.detail_cursor = back;
                }
                _ => {}
            }
            return;
        }
        if rows.is_empty() {
            if matches!(action, Action::Left) {
                self.focus = Focus::Tree;
            }
            return;
        }
        let cursor = self.detail_cursor.min(rows.len() - 1);
        let row = &rows[cursor];
        let parent = rows[..=cursor]
            .iter()
            .rposition(|r| !r.is_member)
            .unwrap_or(0);
        match action {
            Action::Up => self.detail_cursor = cursor.saturating_sub(1),
            Action::Down => self.detail_cursor = (cursor + 1).min(rows.len() - 1),
            Action::Right => {
                self.collapsed.remove(&row.symbol_key);
            }
            Action::Open => self.open_selected(row.line),
            Action::Refs => {
                let exported = row.symbol_key.rsplit_once('#').filter(|(file, name)| {
                    self.uses_ready
                        && self.tree.file(file).is_some_and(|f| {
                            f.symbols.iter().any(|s| s.exported && s.name == *name)
                        })
                });
                if let Some((file, name)) = exported {
                    self.refs_view = Some((file.to_string(), name.to_string(), cursor));
                    self.detail_cursor = 0;
                }
            }
            Action::Enter => {
                if !row.collapsible {
                    self.open_selected(row.line);
                } else if !self.collapsed.remove(&row.symbol_key) {
                    self.collapsed.insert(row.symbol_key.clone());
                }
            }
            Action::Left => {
                self.focus = Focus::Tree;
            }
            Action::ExpandAll => {
                for r in rows.iter().filter(|r| r.collapsible) {
                    self.collapsed.remove(&r.symbol_key);
                }
            }
            Action::CollapseAll => {
                for r in rows.iter().filter(|r| r.collapsible) {
                    self.collapsed.insert(r.symbol_key.clone());
                }
                self.detail_cursor = parent;
            }
            _ => {}
        }
    }

    fn open_selected(&mut self, line: usize) {
        if let Some(path) = &self.selected_path {
            self.pending_open = Some((path.clone(), line));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbols::extract;
    use crate::tree::FileEntry;

    fn explorer() -> Explorer {
        let mut e = Explorer::new(PathBuf::from("/nowhere"));
        let svc = extract(
            "export class Svc { a(): void {} b(): void {} }\nexport interface I { x: string }\nexport const k = 1;",
            "src/svc.ts",
        );
        e.tree.insert(
            "src/svc.ts",
            FileEntry {
                symbols: svc.symbols,
                parse_errors: 0,
                module: svc.module,
            },
        );
        e.tree.insert("src/deep/x.ts", FileEntry::default());
        e.tree.insert("top.ts", FileEntry::default());
        e
    }

    fn paths(e: &Explorer) -> Vec<String> {
        e.rows().into_iter().map(|r| r.path).collect()
    }

    #[test]
    fn tree_navigation() {
        let mut e = explorer();
        assert_eq!(paths(&e), vec!["src", "top.ts"]);
        e.apply(Action::Enter);
        assert_eq!(paths(&e), vec!["src", "src/deep", "src/svc.ts", "top.ts"]);
        e.apply(Action::Right);
        assert_eq!(e.selected_path.as_deref(), Some("src/deep"));
        e.apply(Action::Down);
        assert_eq!(e.selected_path.as_deref(), Some("src/svc.ts"));
        e.apply(Action::Left);
        assert_eq!(e.selected_path.as_deref(), Some("src"));
        e.apply(Action::Left);
        assert_eq!(paths(&e), vec!["src", "top.ts"]);
        e.apply(Action::ExpandAll);
        assert_eq!(e.rows().len(), 5);
        e.apply(Action::Down);
        e.apply(Action::CollapseAll);
        assert_eq!(e.selected_path.as_deref(), Some("src"));
        assert_eq!(e.rows().len(), 2);
    }

    #[test]
    fn detail_collapse_remembered_across_files() {
        let mut e = explorer();
        e.apply(Action::ExpandAll);
        e.selected_path = Some("src/svc.ts".into());
        e.apply(Action::Tab);
        assert_eq!(e.focus, Focus::Detail);
        let rows = e.detail_rows();
        assert_eq!(rows.len(), 3 + 2 + 1);
        assert!(rows[0].text.contains("class Svc (2)"));
        e.apply(Action::Down);
        e.apply(Action::Left);
        assert_eq!(e.focus, Focus::Tree);
        e.apply(Action::Tab);
        e.apply(Action::Up);
        assert_eq!(e.detail_cursor, 0);
        e.apply(Action::Enter);
        assert_eq!(e.detail_rows().len(), 3 + 1);
        assert!(e.detail_rows()[0].text.starts_with("▸"));

        e.apply(Action::Tab);
        e.selected_path = Some("top.ts".into());
        e.selected_path = Some("src/svc.ts".into());
        assert!(e.detail_rows()[0].collapsed);
        e.apply(Action::Tab);
        e.apply(Action::ExpandAll);
        assert_eq!(e.detail_rows().len(), 6);
        e.apply(Action::CollapseAll);
        assert_eq!(e.detail_rows().len(), 3);
    }

    #[test]
    fn enter_on_member_opens_and_header_toggles() {
        let mut e = explorer();
        e.apply(Action::ExpandAll);
        e.selected_path = Some("src/svc.ts".into());
        e.focus = Focus::Detail;
        e.apply(Action::Down);
        e.apply(Action::Down);
        assert_eq!(e.detail_cursor, 2);
        e.apply(Action::Enter);
        assert_eq!(e.pending_open, Some(("src/svc.ts".to_string(), 1)));
        e.detail_cursor = 0;
        e.apply(Action::Enter);
        assert!(e.detail_rows()[0].collapsed);
        e.apply(Action::Open);
        assert_eq!(e.pending_open, Some(("src/svc.ts".to_string(), 1)));
    }

    fn type_filter(e: &mut Explorer, text: &str) {
        e.apply(Action::StartFilter);
        for c in text.chars() {
            e.apply(Action::FilterChar(c));
        }
    }

    #[test]
    fn filter_by_path_shows_ancestors_and_all_symbols() {
        let mut e = explorer();
        type_filter(&mut e, "SVC");
        assert_eq!(paths(&e), vec!["src", "src/svc.ts"]);
        assert_eq!(e.selected_path.as_deref(), Some("src"));
        e.apply(Action::Down);
        assert_eq!(e.detail_rows().len(), 6);
        assert_eq!(e.rows()[0].file_count, 1);
    }

    #[test]
    fn filter_by_member_name_narrows_detail() {
        let mut e = explorer();
        type_filter(&mut e, "b");
        assert_eq!(paths(&e), vec!["src", "src/svc.ts"]);
        e.apply(Action::Down);
        let rows = e.detail_rows();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].text.contains("class Svc"));
        assert!(rows[1].text.starts_with("b("));
    }

    #[test]
    fn filter_matches_interface_field_and_symbol_names() {
        let mut e = explorer();
        type_filter(&mut e, "x");
        assert_eq!(
            paths(&e),
            vec!["src", "src/deep", "src/deep/x.ts", "src/svc.ts"]
        );
        e.selected_path = Some("src/svc.ts".into());
        let rows = e.detail_rows();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].text.contains("interface I"));
        assert!(rows[1].text.starts_with("x:"));
        e.apply(Action::FilterBackspace);
        e.apply(Action::FilterChar('k'));
        e.selected_path = Some("src/svc.ts".into());
        let rows = e.detail_rows();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].text.contains("const k"));
    }

    #[test]
    fn filter_accept_keeps_and_cancel_clears() {
        let mut e = explorer();
        type_filter(&mut e, "svc");
        e.apply(Action::FilterAccept);
        assert!(!e.filtering);
        assert_eq!(e.filter, "svc");
        e.apply(Action::Down);
        e.apply(Action::FilterCancel);
        assert!(e.filter.is_empty());
        assert_eq!(paths(&e), vec!["src", "src/deep", "src/svc.ts", "top.ts"]);
        assert_eq!(e.selected_path.as_deref(), Some("src/svc.ts"));
    }

    #[test]
    fn expand_all_persists_for_late_dirs() {
        let mut e = explorer();
        e.apply(Action::ExpandAll);
        e.tree.insert("late/inner/z.ts", FileEntry::default());
        e.scanner = Some(crate::scan::Scanner::new(PathBuf::from("/nowhere")));
        e.scan_step(Duration::from_millis(1));
        assert!(e.expanded.contains("late/inner"));
    }

    fn with_files(files: &[(&str, &str)]) -> Explorer {
        let mut e = Explorer::new(PathBuf::from("/nowhere"));
        for (path, source) in files {
            let x = extract(source, path);
            e.tree.insert(
                path,
                FileEntry {
                    symbols: x.symbols,
                    parse_errors: 0,
                    module: x.module,
                },
            );
        }
        e.uses = refs::build(&e.tree, &e.root);
        e.uses_ready = true;
        e
    }

    #[test]
    fn exported_only_by_default_with_toggle() {
        let mut e = with_files(&[("a.ts", "const hidden = 1;\nexport const shown = 2;")]);
        e.selected_path = Some("a.ts".into());
        assert_eq!(e.detail_rows().len(), 1);
        e.apply(Action::ToggleAll);
        let rows = e.detail_rows();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].text.contains("local const hidden"));
        e.apply(Action::ToggleAll);
        assert_eq!(e.detail_rows().len(), 1);
    }

    #[test]
    fn refs_view_lists_importing_files() {
        let mut e = with_files(&[
            ("a.ts", "export const a = 1;\nexport const unused = 2;"),
            ("b.ts", "import { a } from './a';"),
            ("c.ts", "import { a } from './a';"),
        ]);
        e.selected_path = Some("a.ts".into());
        e.focus = Focus::Detail;
        let rows = e.detail_rows();
        assert!(rows[0].text.contains("const a  2 files"));
        assert!(rows[1].text.contains("0 files"));
        e.apply(Action::Down);
        e.apply(Action::Up);
        e.apply(Action::Refs);
        let rows = e.detail_rows();
        assert_eq!(
            rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            vec!["b.ts", "c.ts"]
        );
        e.apply(Action::Down);
        assert_eq!(e.detail_cursor, 1);
        e.apply(Action::Enter);
        assert_eq!(e.pending_open, None);
        e.apply(Action::Refs);
        assert!(e.refs_view.is_none());
        assert!(e.detail_rows()[0].text.contains("const a"));
    }
}
