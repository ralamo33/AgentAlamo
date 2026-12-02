use crate::refs::ModuleInfo;
use crate::symbols::Symbol;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Default)]
pub struct FileEntry {
    pub symbols: Vec<Symbol>,
    pub parse_errors: usize,
    pub module: ModuleInfo,
}

#[derive(Debug, Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: BTreeMap<String, FileEntry>,
}

#[derive(Debug, Default)]
pub struct Tree {
    root: Dir,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub expanded: bool,
    pub parent: Option<String>,
    pub file_count: usize,
}

pub type Keep<'a> = Option<&'a dyn Fn(&str, &FileEntry) -> bool>;

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

impl Dir {
    fn file_count(&self, prefix: &str, keep: Keep) -> usize {
        let own = self
            .files
            .iter()
            .filter(|(name, entry)| keep.is_none_or(|k| k(&join(prefix, name), entry)))
            .count();
        own + self
            .dirs
            .iter()
            .map(|(name, dir)| dir.file_count(&join(prefix, name), keep))
            .sum::<usize>()
    }

    fn rows(
        &self,
        prefix: &str,
        depth: usize,
        expanded: &HashSet<String>,
        closed: &HashSet<String>,
        keep: Keep,
        out: &mut Vec<TreeRow>,
    ) {
        let parent = (!prefix.is_empty()).then(|| prefix.to_string());
        for (name, dir) in &self.dirs {
            let path = join(prefix, name);
            let file_count = dir.file_count(&path, keep);
            if keep.is_some() && file_count == 0 {
                continue;
            }
            let open = if keep.is_some() {
                !closed.contains(&path)
            } else {
                expanded.contains(&path)
            };
            out.push(TreeRow {
                path: path.clone(),
                name: name.clone(),
                depth,
                is_dir: true,
                expanded: open,
                parent: parent.clone(),
                file_count,
            });
            if open {
                dir.rows(&path, depth + 1, expanded, closed, keep, out);
            }
        }
        for (name, entry) in &self.files {
            let path = join(prefix, name);
            if keep.is_some_and(|k| !k(&path, entry)) {
                continue;
            }
            out.push(TreeRow {
                path,
                name: name.clone(),
                depth,
                is_dir: false,
                expanded: false,
                parent: parent.clone(),
                file_count: 0,
            });
        }
    }

    fn files<'a>(&'a self, prefix: &str, out: &mut Vec<(String, &'a FileEntry)>) {
        for (name, dir) in &self.dirs {
            dir.files(&join(prefix, name), out);
        }
        for (name, entry) in &self.files {
            out.push((join(prefix, name), entry));
        }
    }

    fn dir_paths(&self, prefix: &str, out: &mut Vec<String>) {
        for (name, dir) in &self.dirs {
            let path = join(prefix, name);
            out.push(path.clone());
            dir.dir_paths(&path, out);
        }
    }
}

impl Tree {
    pub fn insert(&mut self, rel_path: &str, entry: FileEntry) {
        let mut parts: Vec<&str> = rel_path.split('/').collect();
        let file = parts.pop().unwrap_or_default();
        let mut dir = &mut self.root;
        for part in parts {
            dir = dir.dirs.entry(part.to_string()).or_default();
        }
        dir.files.insert(file.to_string(), entry);
    }

    pub fn file(&self, rel_path: &str) -> Option<&FileEntry> {
        let mut parts: Vec<&str> = rel_path.split('/').collect();
        let file = parts.pop()?;
        let mut dir = &self.root;
        for part in parts {
            dir = dir.dirs.get(part)?;
        }
        dir.files.get(file)
    }

    pub fn rows(&self, expanded: &HashSet<String>, closed: &HashSet<String>, keep: Keep) -> Vec<TreeRow> {
        let mut out = Vec::new();
        self.root.rows("", 0, expanded, closed, keep, &mut out);
        out
    }

    pub fn files(&self) -> Vec<(String, &FileEntry)> {
        let mut out = Vec::new();
        self.root.files("", &mut out);
        out
    }

    pub fn dir_paths(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.root.dir_paths("", &mut out);
        out
    }

    #[cfg(test)]
    pub fn file_count(&self) -> usize {
        self.root.file_count("", None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Tree {
        let mut t = Tree::default();
        for p in [
            "b.ts",
            "src/z.ts",
            "src/a/x.ts",
            "src/a/y.tsx",
            "a.ts",
            "lib/q.ts",
        ] {
            t.insert(p, FileEntry::default());
        }
        t
    }

    #[test]
    fn dirs_before_files_alphabetical() {
        let mut expanded = HashSet::new();
        expanded.insert("src".to_string());
        expanded.insert("src/a".to_string());
        let paths: Vec<_> = tree()
            .rows(&expanded, &HashSet::new(), None)
            .into_iter()
            .map(|r| r.path)
            .collect();
        assert_eq!(
            paths,
            vec![
                "lib",
                "src",
                "src/a",
                "src/a/x.ts",
                "src/a/y.tsx",
                "src/z.ts",
                "a.ts",
                "b.ts"
            ]
        );
    }

    #[test]
    fn collapsed_hides_children_and_counts_files() {
        let rows = tree().rows(&HashSet::new(), &HashSet::new(), None);
        assert_eq!(rows.len(), 4);
        let src = rows.iter().find(|r| r.path == "src").unwrap();
        assert_eq!(src.file_count, 3);
        assert!(!src.expanded);
    }

    #[test]
    fn lookup_and_dirs() {
        let t = tree();
        assert!(t.file("src/a/x.ts").is_some());
        assert!(t.file("src/a/nope.ts").is_none());
        assert_eq!(t.dir_paths(), vec!["lib", "src", "src/a"]);
        assert_eq!(t.file_count(), 6);
    }
}
