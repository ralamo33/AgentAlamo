use crate::tree::{FileEntry, Tree};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportName {
    Named(String),
    Default,
    Namespace(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub source: String,
    pub name: ImportName,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReExportKind {
    Named { imported: String, exported: String },
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReExport {
    pub source: String,
    pub kind: ReExportKind,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    pub imports: Vec<Import>,
    pub reexports: Vec<ReExport>,
    pub aliases: Vec<(String, String)>,
}

pub fn namespace_uses(source: &str, local: &str) -> Vec<String> {
    let prefix = format!("{local}.");
    let mut used = Vec::new();
    for (at, _) in source.match_indices(&prefix) {
        let before = source[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.') {
            continue;
        }
        let word: String = source[at + prefix.len()..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
            .collect();
        if !word.is_empty() && !used.contains(&word) {
            used.push(word);
        }
    }
    used
}

pub type Uses = HashMap<String, HashMap<String, Vec<String>>>;

struct Resolver<'a> {
    known: &'a HashSet<String>,
    base_url: String,
    paths: Vec<(String, Vec<String>)>,
}

impl<'a> Resolver<'a> {
    fn new(root: &Path, known: &'a HashSet<String>) -> Self {
        let mut resolver = Self {
            known,
            base_url: String::new(),
            paths: Vec::new(),
        };
        let Ok(raw) = std::fs::read_to_string(root.join("tsconfig.json")) else {
            return resolver;
        };
        let chars: Vec<char> = raw.chars().collect();
        let mut clean = String::with_capacity(raw.len());
        let mut i = 0;
        let mut in_string = false;
        while i < chars.len() {
            let c = chars[i];
            if in_string {
                clean.push(c);
                if c == '\\' && i + 1 < chars.len() {
                    clean.push(chars[i + 1]);
                    i += 1;
                } else if c == '"' {
                    in_string = false;
                }
            } else if c == '"' {
                in_string = true;
                clean.push(c);
            } else if c == '/' && chars.get(i + 1) == Some(&'/') {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            } else if c == '/' && chars.get(i + 1) == Some(&'*') {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
                continue;
            } else if c == ',' {
                let next = chars[i + 1..].iter().find(|n| !n.is_whitespace());
                if !matches!(next, Some('}' | ']')) {
                    clean.push(c);
                }
            } else {
                clean.push(c);
            }
            i += 1;
        }
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&clean) else {
            return resolver;
        };
        let options = &json["compilerOptions"];
        if let Some(base) = options["baseUrl"].as_str() {
            resolver.base_url = base.trim_matches('.').trim_matches('/').to_string();
        }
        if let Some(paths) = options["paths"].as_object() {
            for (pattern, targets) in paths {
                let targets = targets
                    .as_array()
                    .map(|a| a.iter().filter_map(|t| t.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                resolver.paths.push((pattern.clone(), targets));
            }
        }
        resolver
    }

    fn lookup(&self, base: &str) -> Option<String> {
        let stripped = ["js", "jsx", "mjs", "cjs"]
            .iter()
            .find_map(|ext| base.strip_suffix(&format!(".{ext}")));
        [Some(base), stripped]
            .into_iter()
            .flatten()
            .flat_map(|b| {
                ["", ".ts", ".tsx", ".py", "/index.ts", "/index.tsx", "/__init__.py"]
                    .iter()
                    .map(move |suffix| format!("{b}{suffix}"))
            })
            .find(|candidate| self.known.contains(candidate))
    }

    fn resolve(&self, importer: &str, spec: &str) -> Option<String> {
        if let Some(module) = spec.strip_prefix("py:") {
            return self.lookup(module).or_else(|| self.lookup(&format!("src/{module}")));
        }
        if spec.starts_with('.') {
            let mut parts: Vec<&str> = importer.split('/').collect();
            parts.pop();
            for part in spec.split('/') {
                match part {
                    "." | "" => {}
                    ".." => {
                        parts.pop()?;
                    }
                    other => parts.push(other),
                }
            }
            return self.lookup(&parts.join("/"));
        }
        let join = |target: &str| {
            if self.base_url.is_empty() {
                target.trim_start_matches("./").to_string()
            } else {
                format!("{}/{}", self.base_url, target.trim_start_matches("./"))
            }
        };
        for (pattern, targets) in &self.paths {
            let captured = match pattern.split_once('*') {
                Some((prefix, suffix)) => spec
                    .strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(suffix)),
                None => (pattern == spec).then_some(""),
            };
            let Some(captured) = captured else {
                continue;
            };
            for target in targets {
                if let Some(found) = self.lookup(&join(&target.replace('*', captured))) {
                    return Some(found);
                }
            }
        }
        if self.base_url.is_empty() && self.paths.is_empty() {
            return None;
        }
        self.lookup(&join(spec))
    }
}

fn origin(
    files: &HashMap<&str, &FileEntry>,
    resolver: &Resolver,
    file: &str,
    name: &str,
    seen: &mut HashSet<(String, String)>,
) -> Option<(String, String)> {
    if !seen.insert((file.to_string(), name.to_string())) {
        return None;
    }
    let entry = files.get(file)?;
    let default_symbol = (name == "default")
        .then(|| entry.symbols.iter().find(|s| s.is_default))
        .flatten()
        .map(|s| s.name.clone());
    let local = default_symbol
        .or_else(|| {
            entry
                .module
                .aliases
                .iter()
                .find(|(exported, _)| exported == name)
                .map(|(_, local)| local.clone())
        })
        .or_else(|| {
            entry
                .symbols
                .iter()
                .find(|s| s.exported && s.name == name)
                .map(|s| s.name.clone())
        });
    if let Some(local) = local {
        return Some((file.to_string(), local));
    }
    for reexport in &entry.module.reexports {
        let Some(target) = resolver.resolve(file, &reexport.source) else {
            continue;
        };
        let wanted = match &reexport.kind {
            ReExportKind::Named { imported, exported } if exported == name => imported.as_str(),
            ReExportKind::Named { .. } => continue,
            ReExportKind::All => name,
        };
        if let Some(found) = origin(files, resolver, &target, wanted, seen) {
            return Some(found);
        }
    }
    None
}

pub fn build(tree: &Tree, root: &Path) -> Uses {
    let files = tree.files();
    let known: HashSet<String> = files.iter().map(|(path, _)| path.clone()).collect();
    let by_path: HashMap<&str, &FileEntry> = files
        .iter()
        .map(|(path, entry)| (path.as_str(), *entry))
        .collect();
    let resolver = Resolver::new(root, &known);
    let mut found: HashMap<(String, String), BTreeSet<String>> = HashMap::new();
    for (importer, entry) in &files {
        for import in &entry.module.imports {
            let Some(target) = resolver.resolve(importer, &import.source) else {
                continue;
            };
            let names = match &import.name {
                ImportName::Named(name) => vec![name.clone()],
                ImportName::Default => vec!["default".to_string()],
                ImportName::Namespace(used) => used.clone(),
            };
            for name in names {
                let Some((file, symbol)) =
                    origin(&by_path, &resolver, &target, &name, &mut HashSet::new())
                else {
                    continue;
                };
                if &file != importer {
                    found.entry((file, symbol)).or_default().insert(importer.clone());
                }
            }
        }
    }
    let mut uses: Uses = HashMap::new();
    for ((file, symbol), importers) in found {
        uses.entry(file)
            .or_default()
            .insert(symbol, importers.into_iter().collect());
    }
    uses
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbols::extract;

    fn tree(files: &[(&str, &str)]) -> Tree {
        let mut tree = Tree::default();
        for (path, source) in files {
            let extraction = extract(source, path);
            tree.insert(
                path,
                FileEntry {
                    symbols: extraction.symbols,
                    parse_errors: 0,
                    module: extraction.module,
                },
            );
        }
        tree
    }

    fn importers<'a>(uses: &'a Uses, file: &str, symbol: &str) -> Vec<&'a str> {
        uses.get(file)
            .and_then(|m| m.get(symbol))
            .map(|v| v.iter().map(String::as_str).collect())
            .unwrap_or_default()
    }

    #[test]
    fn named_default_and_namespace_imports() {
        let t = tree(&[
            ("src/a.ts", "export const a = 1;\nexport const b = 2;\nexport default class D {}"),
            ("src/x.ts", "import { a } from './a';\nimport D from './a';\nexport const x = a;"),
            ("src/y.ts", "import * as m from './a.js';\nm.b;\nm.b;"),
            ("src/z.ts", "import { a as renamed } from './a';"),
            ("src/self.ts", "export const s = 1;\nexport const t = s;"),
        ]);
        let uses = build(&t, Path::new("/nowhere"));
        assert_eq!(importers(&uses, "src/a.ts", "a"), vec!["src/x.ts", "src/z.ts"]);
        assert_eq!(importers(&uses, "src/a.ts", "b"), vec!["src/y.ts"]);
        assert_eq!(importers(&uses, "src/a.ts", "D"), vec!["src/x.ts"]);
        assert!(importers(&uses, "src/self.ts", "s").is_empty());
    }

    #[test]
    fn follows_barrels_and_skips_reexport_as_use() {
        let t = tree(&[
            ("lib/impl.ts", "export const deep = 1;\nexport const other = 2;\nconst hidden = 3;\nexport { hidden as shown };"),
            ("lib/mid.ts", "export * from './impl';"),
            ("lib/index.ts", "export { deep as renamed } from './mid';"),
            ("app/use.ts", "import { renamed } from '../lib';\nimport { shown } from '../lib/mid';"),
        ]);
        let uses = build(&t, Path::new("/nowhere"));
        assert_eq!(importers(&uses, "lib/impl.ts", "deep"), vec!["app/use.ts"]);
        assert_eq!(importers(&uses, "lib/impl.ts", "hidden"), vec!["app/use.ts"]);
        assert!(importers(&uses, "lib/impl.ts", "other").is_empty());
    }

    #[test]
    fn tsconfig_paths_and_cycles() {
        let root = std::env::temp_dir().join(format!("zs-refs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("tsconfig.json"),
            "{\n // comment\n \"compilerOptions\": { \"baseUrl\": \".\", \"paths\": { \"@/*\": [\"src/*\"], }, },\n}",
        )
        .unwrap();
        let t = tree(&[
            ("src/util.ts", "export const u = 1;"),
            ("src/app.ts", "import { u } from '@/util';\nimport { v } from 'src/util';"),
            ("src/c1.ts", "export * from './c2';"),
            ("src/c2.ts", "export * from './c1';"),
            ("src/c3.ts", "import { nope } from './c1';"),
        ]);
        let uses = build(&t, &root);
        assert_eq!(importers(&uses, "src/util.ts", "u"), vec!["src/app.ts"]);
        assert!(importers(&uses, "src/util.ts", "v").is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn python_imports_and_package_barrels() {
        let t = tree(&[
            ("src/pkg/__init__.py", "from .models import User\nfrom .util import *"),
            ("src/pkg/models.py", "class User: ...\nclass Other: ..."),
            ("src/pkg/util.py", "def helper(): ..."),
            ("src/app/main.py", "from pkg import User, helper\nfrom pkg.models import Other\nfrom pkg import util\nutil.helper()"),
            ("src/app/rel.py", "from ..pkg.models import User as U"),
        ]);
        let uses = build(&t, Path::new("/nowhere"));
        assert_eq!(importers(&uses, "src/pkg/models.py", "User"), vec!["src/app/main.py", "src/app/rel.py"]);
        assert_eq!(importers(&uses, "src/pkg/models.py", "Other"), vec!["src/app/main.py"]);
        assert_eq!(importers(&uses, "src/pkg/util.py", "helper"), vec!["src/app/main.py"]);
    }
}
