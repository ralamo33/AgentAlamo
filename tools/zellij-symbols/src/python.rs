use crate::refs::{namespace_uses, Import, ImportName, ReExport, ReExportKind};
use crate::symbols::{Extraction, Member, MemberKind, Symbol, SymbolKind};
use rustpython_parser::ast::{self, Constant, Expr, Ranged, Stmt};
use rustpython_parser::Parse;

struct Py<'s> {
    src: &'s str,
    line_starts: Vec<usize>,
}

fn last_segment(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(n) => Some(n.id.as_str()),
        Expr::Attribute(a) => Some(a.attr.as_str()),
        Expr::Subscript(s) => last_segment(&s.value),
        _ => None,
    }
}

fn target_name(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(n) => Some(n.id.as_str()),
        _ => None,
    }
}

fn visibility(name: &str) -> &'static str {
    if name.starts_with("__") && !name.ends_with("__") {
        "private "
    } else if name.starts_with('_') && !name.starts_with("__") {
        "protected "
    } else {
        ""
    }
}

impl Py<'_> {
    fn text(&self, node: &impl Ranged) -> String {
        let range = node.range();
        self.src[range.start().to_usize()..range.end().to_usize()]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn line(&self, node: &impl Ranged) -> usize {
        let offset = node.range().start().to_usize();
        self.line_starts.partition_point(|&s| s <= offset)
    }

    fn doc(&self, body: &[Stmt]) -> Option<String> {
        let Some(Stmt::Expr(e)) = body.first() else {
            return None;
        };
        let Expr::Constant(c) = &*e.value else {
            return None;
        };
        let Constant::Str(text) = &c.value else {
            return None;
        };
        text.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(String::from)
    }

    fn params(&self, args: &ast::Arguments) -> String {
        let with_default = |a: &ast::ArgWithDefault| {
            let mut out = a.def.arg.to_string();
            if let Some(ann) = &a.def.annotation {
                out.push_str(&format!(": {}", self.text(&**ann)));
            }
            if let Some(default) = &a.default {
                out.push_str(&format!(" = {}", self.text(&**default)));
            }
            out
        };
        let named = |prefix: &str, a: &ast::Arg| {
            let mut out = format!("{prefix}{}", a.arg);
            if let Some(ann) = &a.annotation {
                out.push_str(&format!(": {}", self.text(&**ann)));
            }
            out
        };
        let mut parts: Vec<String> = args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .map(with_default)
            .collect();
        if parts.first().is_some_and(|p| p == "self" || p == "cls") {
            parts.remove(0);
        }
        if let Some(v) = &args.vararg {
            parts.push(named("*", v));
        }
        parts.extend(args.kwonlyargs.iter().map(with_default));
        if let Some(k) = &args.kwarg {
            parts.push(named("**", k));
        }
        format!("({})", parts.join(", "))
    }

    fn function_signature(&self, args: &ast::Arguments, returns: &Option<Box<Expr>>) -> String {
        let mut out = self.params(args);
        if let Some(r) = returns {
            out.push_str(&format!(" -> {}", self.text(&**r)));
        }
        out
    }

    fn method(
        &self,
        name: &str,
        node: &impl Ranged,
        args: &ast::Arguments,
        returns: &Option<Box<Expr>>,
        decorators: &[Expr],
        body: &[Stmt],
        is_async: bool,
    ) -> Member {
        let decorated = |wanted: &[&str]| {
            decorators
                .iter()
                .any(|d| last_segment(d).is_some_and(|n| wanted.contains(&n)))
        };
        let property = decorated(&["property", "cached_property", "setter", "getter", "deleter"]);
        let signature = if property {
            returns.as_ref().map(|r| self.text(&**r)).unwrap_or_default()
        } else {
            self.function_signature(args, returns)
        };
        Member {
            kind: if property { MemberKind::Field } else { MemberKind::Method },
            access: visibility(name),
            name: name.to_string(),
            signature,
            line: self.line(node),
            is_async,
            is_static: decorated(&["staticmethod", "classmethod"]),
            doc: self.doc(body),
            ..Member::default()
        }
    }

    fn self_fields(&self, body: &[Stmt], members: &mut Vec<Member>) {
        for stmt in body {
            let (targets, annotation): (Vec<&Expr>, Option<&Expr>) = match stmt {
                Stmt::Assign(a) => (a.targets.iter().collect(), None),
                Stmt::AnnAssign(a) => (vec![&*a.target], Some(&*a.annotation)),
                _ => continue,
            };
            for target in targets {
                let Expr::Attribute(attr) = target else {
                    continue;
                };
                if target_name(&attr.value) != Some("self") {
                    continue;
                }
                let name = attr.attr.as_str();
                if members.iter().any(|m| m.name == name) {
                    continue;
                }
                members.push(Member {
                    kind: MemberKind::Field,
                    access: visibility(name),
                    name: name.to_string(),
                    signature: annotation.map(|a| self.text(a)).unwrap_or_default(),
                    line: self.line(stmt),
                    ..Member::default()
                });
            }
        }
    }

    fn class(&self, c: &ast::StmtClassDef) -> Symbol {
        let bases: Vec<String> = c.bases.iter().map(|b| self.text(b)).collect();
        let base_names: Vec<&str> = c.bases.iter().filter_map(last_segment).collect();
        let is_enum = base_names
            .iter()
            .any(|n| matches!(*n, "Enum" | "IntEnum" | "StrEnum" | "Flag" | "IntFlag"));
        let is_interface = base_names.iter().any(|n| matches!(*n, "Protocol" | "TypedDict"));
        let kind = if is_enum {
            SymbolKind::Enum
        } else if is_interface {
            SymbolKind::Interface
        } else {
            SymbolKind::Class
        };
        let mut members: Vec<Member> = Vec::new();
        for stmt in &c.body {
            match stmt {
                Stmt::FunctionDef(f) => {
                    let member = self.method(&f.name, f, &f.args, &f.returns, &f.decorator_list, &f.body, false);
                    if members.iter().all(|m| m.name != member.name) {
                        members.push(member);
                    }
                    if f.name.as_str() == "__init__" {
                        self.self_fields(&f.body, &mut members);
                    }
                }
                Stmt::AsyncFunctionDef(f) => {
                    let member = self.method(&f.name, f, &f.args, &f.returns, &f.decorator_list, &f.body, true);
                    if members.iter().all(|m| m.name != member.name) {
                        members.push(member);
                    }
                }
                Stmt::AnnAssign(a) => {
                    let Some(name) = target_name(&a.target) else {
                        continue;
                    };
                    members.push(Member {
                        kind: if is_enum { MemberKind::Variant } else { MemberKind::Field },
                        access: visibility(name),
                        name: name.to_string(),
                        signature: if is_enum {
                            a.value.as_ref().map(|v| self.text(&**v)).unwrap_or_default()
                        } else {
                            self.text(&*a.annotation)
                        },
                        line: self.line(stmt),
                        ..Member::default()
                    });
                }
                Stmt::Assign(a) => {
                    for name in a.targets.iter().filter_map(target_name) {
                        if name.starts_with("__") && name.ends_with("__") {
                            continue;
                        }
                        members.push(Member {
                            kind: if is_enum { MemberKind::Variant } else { MemberKind::Field },
                            access: if is_enum { "" } else { visibility(name) },
                            name: name.to_string(),
                            signature: if is_enum { self.text(&*a.value) } else { String::new() },
                            line: self.line(stmt),
                            ..Member::default()
                        });
                    }
                }
                _ => {}
            }
        }
        let extends = bases.first().cloned().filter(|_| kind == SymbolKind::Class);
        Symbol {
            kind,
            name: c.name.to_string(),
            line: self.line(c),
            is_default: false,
            exported: false,
            is_async: false,
            signature: String::new(),
            extends,
            implements: if kind == SymbolKind::Class { bases.into_iter().skip(1).collect() } else { Vec::new() },
            doc: self.doc(&c.body),
            members,
        }
    }

    fn function(&self, name: &str, node: &impl Ranged, args: &ast::Arguments, returns: &Option<Box<Expr>>, body: &[Stmt], is_async: bool) -> Symbol {
        Symbol {
            kind: SymbolKind::Function,
            name: name.to_string(),
            line: self.line(node),
            is_default: false,
            exported: false,
            is_async,
            signature: self.function_signature(args, returns),
            extends: None,
            implements: Vec::new(),
            doc: self.doc(body),
            members: Vec::new(),
        }
    }

    fn variable(&self, name: &str, stmt: &Stmt, annotation: Option<&Expr>, value: Option<&Expr>) -> Symbol {
        let annotation_name = annotation.and_then(last_segment);
        let value_is_alias = value.is_some_and(|v| match v {
            Expr::Subscript(_) => last_segment(v)
                .is_some_and(|n| matches!(n, "Union" | "Optional" | "Literal" | "Callable" | "Annotated")),
            Expr::Call(c) => last_segment(&c.func)
                .is_some_and(|n| matches!(n, "TypeVar" | "NewType" | "ParamSpec")),
            _ => false,
        });
        let alias = annotation_name == Some("TypeAlias") || (annotation.is_none() && value_is_alias);
        let signature = if alias {
            value.map(|v| self.text(v)).unwrap_or_default()
        } else {
            annotation.map(|a| self.text(a)).unwrap_or_default()
        };
        Symbol {
            kind: if alias { SymbolKind::Type } else { SymbolKind::Const },
            name: name.to_string(),
            line: self.line(stmt),
            is_default: false,
            exported: false,
            is_async: false,
            signature,
            extends: None,
            implements: Vec::new(),
            doc: None,
            members: Vec::new(),
        }
    }
}

fn module_path(level: usize, module: Option<&str>) -> String {
    let dots = match level {
        0 => "py:".to_string(),
        1 => "./".to_string(),
        n => "../".repeat(n - 1),
    };
    let tail = module.map(|m| m.replace('.', "/")).unwrap_or_default();
    match (level, tail.is_empty()) {
        (1, true) => ".".to_string(),
        (n, true) if n > 1 => dots.trim_end_matches('/').to_string(),
        _ => format!("{dots}{tail}"),
    }
}

fn all_names(body: &[Stmt]) -> Option<Vec<String>> {
    body.iter().find_map(|stmt| {
        let Stmt::Assign(a) = stmt else {
            return None;
        };
        if a.targets.iter().filter_map(target_name).all(|n| n != "__all__") {
            return None;
        }
        let elts = match &*a.value {
            Expr::List(l) => &l.elts,
            Expr::Tuple(t) => &t.elts,
            _ => return None,
        };
        Some(
            elts.iter()
                .filter_map(|e| match e {
                    Expr::Constant(c) => match &c.value {
                        Constant::Str(s) => Some(s.clone()),
                        _ => None,
                    },
                    _ => None,
                })
                .collect(),
        )
    })
}

pub fn extract(source: &str, path: &str) -> Extraction {
    let Ok(body) = ast::Suite::parse(source, path) else {
        return Extraction {
            parse_errors: 1,
            ..Extraction::default()
        };
    };
    let mut line_starts = vec![0];
    line_starts.extend(source.match_indices('\n').map(|(i, _)| i + 1));
    let py = Py { src: source, line_starts };
    let is_init = path.ends_with("__init__.py");
    let all = all_names(&body);
    let mut extraction = Extraction::default();
    for stmt in &body {
        match stmt {
            Stmt::ClassDef(c) => extraction.symbols.push(py.class(c)),
            Stmt::FunctionDef(f) => {
                extraction.symbols.push(py.function(&f.name, f, &f.args, &f.returns, &f.body, false))
            }
            Stmt::AsyncFunctionDef(f) => {
                extraction.symbols.push(py.function(&f.name, f, &f.args, &f.returns, &f.body, true))
            }
            Stmt::AnnAssign(a) => {
                if let Some(name) = target_name(&a.target) {
                    extraction
                        .symbols
                        .push(py.variable(name, stmt, Some(&a.annotation), a.value.as_deref()));
                }
            }
            Stmt::Assign(a) => {
                for name in a.targets.iter().filter_map(target_name) {
                    if name != "__all__" {
                        extraction.symbols.push(py.variable(name, stmt, None, Some(&a.value)));
                    }
                }
            }
            Stmt::Import(i) => {
                for alias in &i.names {
                    let local = alias.asname.as_deref().unwrap_or(alias.name.as_str());
                    extraction.module.imports.push(Import {
                        source: module_path(0, Some(&alias.name)),
                        name: ImportName::Namespace(namespace_uses(source, local)),
                    });
                }
            }
            Stmt::ImportFrom(i) => {
                let level = i.level.map_or(0, |l| l.to_usize());
                let module = i.module.as_deref();
                let from = module_path(level, module);
                for alias in &i.names {
                    let imported = alias.name.as_str();
                    if imported == "*" {
                        extraction.module.reexports.push(ReExport {
                            source: from.clone(),
                            kind: ReExportKind::All,
                        });
                        continue;
                    }
                    let local = alias.asname.as_deref().unwrap_or(imported);
                    if is_init {
                        extraction.module.reexports.push(ReExport {
                            source: from.clone(),
                            kind: ReExportKind::Named {
                                imported: imported.to_string(),
                                exported: local.to_string(),
                            },
                        });
                        continue;
                    }
                    extraction.module.imports.push(Import {
                        source: from.clone(),
                        name: ImportName::Named(imported.to_string()),
                    });
                    let submodule = match module {
                        Some(m) => format!("{m}.{imported}"),
                        None => imported.to_string(),
                    };
                    extraction.module.imports.push(Import {
                        source: module_path(level, Some(&submodule)),
                        name: ImportName::Namespace(namespace_uses(source, local)),
                    });
                }
            }
            _ => {}
        }
    }
    for symbol in &mut extraction.symbols {
        symbol.exported = match &all {
            Some(names) => names.contains(&symbol.name),
            None => !symbol.name.starts_with('_'),
        };
    }
    extraction
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_members_and_exports() {
        let src = r#"
__all__ = ["Shape", "area"]
from enum import Enum
from typing import Protocol, Union, TypeAlias

class Color(Enum):
    RED = 1
    GREEN = "g"

class Greeter(Protocol):
    def greet(self, name: str) -> str: ...

class Shape(Base, Mixin):
    """A shape."""
    sides: int = 0
    def __init__(self, n):
        self.n = n
        self._cache: dict = {}
    @property
    def size(self) -> int: ...
    @staticmethod
    async def make(x, *rest, key=None, **kw) -> "Shape": ...
    def _hidden(self): ...

def area(s: Shape, scale: float = 1.0) -> float:
    """Compute."""

Number = Union[int, float]
Alias: TypeAlias = "Shape"
LIMIT = 3
"#;
        let out = extract(src, "m.py");
        let by = |n: &str| out.symbols.iter().find(|s| s.name == n).unwrap();
        assert_eq!(by("Color").kind, SymbolKind::Enum);
        assert_eq!(by("Color").members[1].signature, "\"g\"");
        assert_eq!(by("Color").members[0].kind, MemberKind::Variant);
        assert_eq!(by("Greeter").kind, SymbolKind::Interface);
        assert_eq!(by("Greeter").members[0].signature, "(name: str) -> str");
        let shape = by("Shape");
        assert_eq!(shape.extends.as_deref(), Some("Base"));
        assert_eq!(shape.implements, vec!["Mixin"]);
        assert_eq!(shape.doc.as_deref(), Some("A shape."));
        let member = |n: &str| shape.members.iter().find(|m| m.name == n).unwrap();
        assert_eq!(member("sides").signature, "int");
        assert_eq!(member("n").kind, MemberKind::Field);
        assert_eq!(member("_cache").access, "protected ");
        assert_eq!(member("size").kind, MemberKind::Field);
        assert!(member("make").is_async && member("make").is_static);
        assert_eq!(member("make").signature, "(x, *rest, key = None, **kw) -> \"Shape\"");
        assert_eq!(by("area").signature, "(s: Shape, scale: float = 1.0) -> float");
        assert_eq!(by("area").doc.as_deref(), Some("Compute."));
        assert_eq!(by("Number").kind, SymbolKind::Type);
        assert_eq!(by("Alias").kind, SymbolKind::Type);
        assert_eq!(by("LIMIT").kind, SymbolKind::Const);
        assert!(by("Shape").exported && by("area").exported);
        assert!(!by("Color").exported && !by("LIMIT").exported);
    }

    #[test]
    fn underscore_rule_without_all() {
        let out = extract("def a(): ...\ndef _b(): ...", "m.py");
        assert!(out.symbols[0].exported && !out.symbols[1].exported);
    }

    #[test]
    fn imports_and_barrels() {
        let src = "import pkg.util as u\nfrom .models import User as U\nfrom . import helpers\nfrom ..core import x\nfrom app.db import *\nu.run()\nhelpers.go()";
        let out = extract(src, "pkg/m.py");
        let sources: Vec<&str> = out.module.imports.iter().map(|i| i.source.as_str()).collect();
        assert_eq!(
            sources,
            vec!["py:pkg/util", "./models", "./models/User", ".", "./helpers", "../core", "../core/x"]
        );
        assert_eq!(out.module.imports[0].name, ImportName::Namespace(vec!["run".into()]));
        assert_eq!(out.module.imports[4].name, ImportName::Namespace(vec!["go".into()]));
        assert_eq!(out.module.reexports[0].source, "py:app/db");
        let init = extract("from .models import User as U", "pkg/__init__.py");
        assert!(init.module.imports.is_empty());
        assert_eq!(
            init.module.reexports[0].kind,
            ReExportKind::Named { imported: "User".into(), exported: "U".into() }
        );
    }
}
