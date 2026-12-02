use crate::symbols::extract;
use ignore::gitignore::Gitignore;
use crate::tree::{FileEntry, Tree};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

pub fn skip_dir(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "__tests__" | "migrations" | "node_modules" | "__pycache__" | "venv" | "site-packages")
}

pub fn is_source_file(name: &str) -> bool {
    let ts = name.ends_with(".ts") || name.ends_with(".tsx");
    let ts = ts && !name.ends_with(".d.ts") && !name.contains(".test.") && !name.contains(".spec.");
    let py = name.ends_with(".py")
        && !name.starts_with("test_")
        && !name.ends_with("_test.py")
        && name != "conftest.py";
    ts || py
}

pub struct Scanner {
    root: PathBuf,
    pending_dirs: Vec<String>,
    pending_files: Vec<String>,
    pub files_parsed: usize,
    pub files_seen: usize,
    pub unreadable: usize,
    ignores: Vec<(String, Gitignore)>,
}

impl Scanner {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            pending_dirs: vec![String::new()],
            pending_files: Vec::new(),
            files_parsed: 0,
            files_seen: 0,
            unreadable: 0,
            ignores: Vec::new(),
        }
    }

    pub fn is_done(&self) -> bool {
        self.pending_dirs.is_empty() && self.pending_files.is_empty()
    }

    pub fn step(&mut self, budget: Duration, tree: &mut Tree) {
        let start = Instant::now();
        while !self.is_done() && start.elapsed() < budget {
            if let Some(rel) = self.pending_files.pop() {
                self.parse(&rel, tree);
            } else if let Some(rel) = self.pending_dirs.pop() {
                self.list(&rel);
            }
        }
    }

    fn list(&mut self, rel: &str) {
        let Ok(entries) = std::fs::read_dir(self.root.join(rel)) else {
            self.unreadable += 1;
            return;
        };
        let (gitignore, _) = Gitignore::new(self.root.join(rel).join(".gitignore"));
        if !gitignore.is_empty() {
            self.ignores.push((rel.to_string(), gitignore));
        }
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let child = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let wanted = (kind.is_dir() && !skip_dir(&name))
                || (kind.is_file() && is_source_file(&name));
            if !wanted || self.ignored(&child, kind.is_dir()) {
                continue;
            }
            if kind.is_dir() {
                dirs.push(child);
            } else {
                files.push(child);
            }
        }
        dirs.sort_unstable_by(|a, b| b.cmp(a));
        files.sort_unstable_by(|a, b| b.cmp(a));
        self.files_seen += files.len();
        self.pending_dirs.extend(dirs);
        self.pending_files.extend(files);
    }

    fn ignored(&self, child: &str, is_dir: bool) -> bool {
        let absolute = self.root.join(child);
        for (dir, gitignore) in self.ignores.iter().rev() {
            let inside = dir.is_empty() || child.starts_with(&format!("{dir}/"));
            if !inside {
                continue;
            }
            match gitignore.matched(&absolute, is_dir) {
                ignore::Match::Ignore(_) => return true,
                ignore::Match::Whitelist(_) => return false,
                ignore::Match::None => {}
            }
        }
        false
    }

    fn parse(&mut self, rel: &str, tree: &mut Tree) {
        let path = self.root.join(rel);
        let too_big = std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_FILE_BYTES);
        let source = if too_big {
            None
        } else {
            std::fs::read_to_string(&path).ok()
        };
        self.files_parsed += 1;
        let Some(source) = source else {
            self.unreadable += 1;
            return;
        };
        let extraction = extract(&source, Path::new(rel).to_str().unwrap_or(rel));
        tree.insert(
            rel,
            FileEntry {
                symbols: extraction.symbols,
                parse_errors: extraction.parse_errors,
                module: extraction.module,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn filters() {
        assert!(is_source_file("a.ts") && is_source_file("a.tsx"));
        assert!(!is_source_file("a.d.ts"));
        assert!(!is_source_file("a.test.ts"));
        assert!(!is_source_file("a.spec.tsx"));
        assert!(!is_source_file("a.js"));
        assert!(skip_dir("node_modules") && skip_dir("__tests__") && skip_dir("migrations"));
        assert!(skip_dir(".git") && !skip_dir("src"));
    }

    #[test]
    fn scans_fixture_tree() {
        let root = std::env::temp_dir().join(format!("zs-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (p, body) in [
            ("src/a.ts", "export const a = 1;"),
            ("src/a.test.ts", "export const t = 1;"),
            ("src/__tests__/x.ts", "export const t = 1;"),
            ("src/nested/b.tsx", "export function B() {}"),
            ("node_modules/pkg/i.ts", "export const n = 1;"),
            ("empty/only.d.ts", "export const n = 1;"),
            ("migrations/m.ts", "export const m = 1;"),
            (".gitignore", "dist/\n*.gen.ts\n/src/skipme.ts\n"),
            ("dist/out.ts", "export const o = 1;"),
            ("src/a.gen.ts", "export const g = 1;"),
            ("src/skipme.ts", "export const s = 1;"),
            ("src/nested/.gitignore", "local.ts\n"),
            ("src/nested/local.ts", "export const l = 1;"),
        ] {
            let full = root.join(p);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, body).unwrap();
        }
        let mut scanner = Scanner::new(root.clone());
        let mut tree = Tree::default();
        while !scanner.is_done() {
            scanner.step(Duration::from_millis(5), &mut tree);
        }
        assert_eq!(tree.file_count(), 2);
        assert_eq!(tree.dir_paths(), vec!["src", "src/nested"]);
        assert_eq!(scanner.files_parsed, 2);
        assert_eq!(tree.file("src/nested/b.tsx").unwrap().symbols[0].name, "B");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore]
    fn time_real_repo() {
        let root = std::env::var("ZS_ROOT").unwrap();
        let start = Instant::now();
        let mut scanner = Scanner::new(PathBuf::from(root));
        let mut tree = Tree::default();
        while !scanner.is_done() {
            scanner.step(Duration::from_millis(50), &mut tree);
        }
        eprintln!("files={} elapsed={:?}", tree.file_count(), start.elapsed());
    }
}
