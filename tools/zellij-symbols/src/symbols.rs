use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Class, ClassElement, Comment, Declaration, ExportDefaultDeclarationKind, Expression, Function,
    MethodDefinitionKind, Statement, TSAccessibility, TSInterfaceDeclaration, TSSignature,
    TSTypeAnnotation,
};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Class,
    Interface,
    Function,
    Type,
    Enum,
    Const,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKind {
    Method,
    Field,
    Index,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub kind: MemberKind,
    pub name: String,
    pub signature: String,
    pub line: usize,
    pub is_async: bool,
    pub is_static: bool,
    pub optional: bool,
    pub readonly: bool,
    pub doc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub kind: SymbolKind,
    pub name: String,
    pub line: usize,
    pub is_default: bool,
    pub is_async: bool,
    pub signature: String,
    pub extends: Option<String>,
    pub implements: Vec<String>,
    pub doc: Option<String>,
    pub members: Vec<Member>,
}

#[derive(Debug, Default)]
pub struct Extraction {
    pub symbols: Vec<Symbol>,
    pub parse_errors: usize,
}

struct Ctx<'s> {
    src: &'s str,
    comments: &'s [Comment],
    line_starts: Vec<usize>,
}

impl Ctx<'_> {
    fn text(&self, span: Span) -> &str {
        &self.src[span.start as usize..span.end as usize]
    }

    fn line(&self, offset: u32) -> usize {
        self.line_starts.partition_point(|&s| s <= offset as usize)
    }

    fn doc(&self, start: u32) -> Option<String> {
        let i = self.comments.partition_point(|c| c.span.end <= start);
        let comment = self.comments.get(i.checked_sub(1)?)?;
        if !self.src[comment.span.end as usize..start as usize]
            .trim()
            .is_empty()
        {
            return None;
        }
        let text = self.text(comment.span);
        let body = text.strip_prefix("/**")?.strip_suffix("*/")?;
        let first = body
            .lines()
            .map(|l| l.trim().trim_start_matches('*').trim())
            .find(|l| !l.is_empty())?;
        (!first.starts_with('@')).then(|| first.to_string())
    }

    fn signature(&self, type_params: Option<Span>, params: Span, ret: Option<Span>) -> String {
        let start = type_params.map_or(params.start, |s| s.start);
        let end = ret.map_or(params.end, |s| s.end);
        self.text(Span::new(start, end))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn annotation(&self, annotation: &TSTypeAnnotation) -> String {
        let text = self.text(annotation.span);
        text.strip_prefix(':')
            .unwrap_or(text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn function_signature(&self, f: &Function) -> String {
        self.signature(
            f.type_parameters.as_ref().map(|t| t.span),
            f.params.span,
            f.return_type.as_ref().map(|r| r.span),
        )
    }

    fn symbol(&self, kind: SymbolKind, name: &str, start: u32, is_default: bool) -> Symbol {
        Symbol {
            kind,
            name: name.to_string(),
            line: self.line(start),
            is_default,
            is_async: false,
            signature: String::new(),
            extends: None,
            implements: Vec::new(),
            doc: self.doc(start),
            members: Vec::new(),
        }
    }

    fn function(&self, f: &Function, name: &str, start: u32, is_default: bool) -> Symbol {
        let mut s = self.symbol(SymbolKind::Function, name, start, is_default);
        s.is_async = f.r#async;
        s.signature = self.function_signature(f);
        s
    }

    fn class(&self, c: &Class, name: &str, start: u32, is_default: bool) -> Symbol {
        let mut s = self.symbol(SymbolKind::Class, name, start, is_default);
        s.extends = c.heritage.as_ref().map(|h| {
            let end = h
                .type_arguments
                .as_ref()
                .map_or(h.expression.span().end, |t| t.span.end);
            self.text(Span::new(h.expression.span().start, end))
                .to_string()
        });
        s.implements = c
            .implements
            .iter()
            .map(|i| self.text(i.span).to_string())
            .collect();
        for element in &c.body.body {
            let ClassElement::MethodDefinition(m) = element else {
                continue;
            };
            let hidden = matches!(
                m.accessibility,
                Some(TSAccessibility::Private | TSAccessibility::Protected)
            );
            if hidden
                || m.key.is_private_identifier()
                || m.kind == MethodDefinitionKind::Constructor
            {
                continue;
            }
            let prefix = match m.kind {
                MethodDefinitionKind::Get => "get ",
                MethodDefinitionKind::Set => "set ",
                _ => "",
            };
            s.members.push(Member {
                kind: MemberKind::Method,
                name: format!("{prefix}{}", self.text(m.key.span())),
                signature: self.function_signature(&m.value),
                line: self.line(m.span.start),
                is_async: m.value.r#async,
                is_static: m.r#static,
                optional: m.optional,
                readonly: false,
                doc: self.doc(m.span.start),
            });
        }
        s
    }

    fn interface(&self, i: &TSInterfaceDeclaration, start: u32, is_default: bool) -> Symbol {
        let mut s = self.symbol(SymbolKind::Interface, &i.id.name, start, is_default);
        if !i.extends.is_empty() {
            let parts: Vec<_> = i.extends.iter().map(|e| self.text(e.span)).collect();
            s.extends = Some(parts.join(", "));
        }
        for signature in &i.body.body {
            let member = match signature {
                TSSignature::TSPropertySignature(p) => Member {
                    kind: MemberKind::Field,
                    name: self.text(p.key.span()).to_string(),
                    signature: p
                        .type_annotation
                        .as_ref()
                        .map_or(String::new(), |t| self.annotation(t)),
                    line: self.line(p.span.start),
                    is_async: false,
                    is_static: false,
                    optional: p.optional,
                    readonly: p.readonly,
                    doc: self.doc(p.span.start),
                },
                TSSignature::TSMethodSignature(m) => Member {
                    kind: MemberKind::Method,
                    name: self.text(m.key.span()).to_string(),
                    signature: self.signature(
                        m.type_parameters.as_ref().map(|t| t.span),
                        m.params.span,
                        m.return_type.as_ref().map(|r| r.span),
                    ),
                    line: self.line(m.span.start),
                    is_async: false,
                    is_static: false,
                    optional: m.optional,
                    readonly: false,
                    doc: self.doc(m.span.start),
                },
                TSSignature::TSIndexSignature(x) => Member {
                    kind: MemberKind::Index,
                    name: format!("[{}]", self.text(x.parameter.span)),
                    signature: self.annotation(&x.type_annotation),
                    line: self.line(x.span.start),
                    is_async: false,
                    is_static: x.r#static,
                    optional: false,
                    readonly: x.readonly,
                    doc: self.doc(x.span.start),
                },
                _ => continue,
            };
            s.members.push(member);
        }
        s
    }

    fn declaration(&self, declaration: &Declaration, start: u32, out: &mut Vec<Symbol>) {
        match declaration {
            Declaration::FunctionDeclaration(f) => {
                let name = f.id.as_ref().map_or("?", |i| i.name.as_str());
                out.push(self.function(f, name, start, false));
            }
            Declaration::ClassDeclaration(c) => {
                let name = c.id.as_ref().map_or("?", |i| i.name.as_str());
                out.push(self.class(c, name, start, false));
            }
            Declaration::TSInterfaceDeclaration(i) => out.push(self.interface(i, start, false)),
            Declaration::TSTypeAliasDeclaration(t) => {
                out.push(self.symbol(SymbolKind::Type, &t.id.name, start, false))
            }
            Declaration::TSEnumDeclaration(e) => {
                out.push(self.symbol(SymbolKind::Enum, &e.id.name, start, false))
            }
            Declaration::VariableDeclaration(v) => {
                for d in &v.declarations {
                    let name = d.id.get_identifier_name().map_or("?", |n| n.as_str());
                    let symbol = match &d.init {
                        Some(Expression::ArrowFunctionExpression(a)) => {
                            let mut s = self.symbol(SymbolKind::Function, name, start, false);
                            s.is_async = a.r#async;
                            s.signature = self.signature(
                                a.type_parameters.as_ref().map(|t| t.span),
                                a.params.span,
                                a.return_type.as_ref().map(|r| r.span),
                            );
                            s
                        }
                        Some(Expression::FunctionExpression(f)) => {
                            self.function(f, name, start, false)
                        }
                        _ => {
                            let mut s = self.symbol(SymbolKind::Const, name, start, false);
                            s.signature = d
                                .type_annotation
                                .as_ref()
                                .map_or(String::new(), |t| self.annotation(t));
                            s
                        }
                    };
                    out.push(symbol);
                }
            }
            _ => {}
        }
    }

    fn default_export(&self, kind: &ExportDefaultDeclarationKind, start: u32) -> Option<Symbol> {
        match kind {
            ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                let name = f.id.as_ref().map_or("default", |i| i.name.as_str());
                Some(self.function(f, name, start, true))
            }
            ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                let name = c.id.as_ref().map_or("default", |i| i.name.as_str());
                Some(self.class(c, name, start, true))
            }
            ExportDefaultDeclarationKind::TSInterfaceDeclaration(i) => {
                Some(self.interface(i, start, true))
            }
            ExportDefaultDeclarationKind::ArrowFunctionExpression(a) => {
                let mut s = self.symbol(SymbolKind::Function, "default", start, true);
                s.is_async = a.r#async;
                s.signature = self.signature(
                    a.type_parameters.as_ref().map(|t| t.span),
                    a.params.span,
                    a.return_type.as_ref().map(|r| r.span),
                );
                Some(s)
            }
            ExportDefaultDeclarationKind::FunctionExpression(f) => {
                let name = f.id.as_ref().map_or("default", |i| i.name.as_str());
                Some(self.function(f, name, start, true))
            }
            ExportDefaultDeclarationKind::ClassExpression(c) => {
                let name = c.id.as_ref().map_or("default", |i| i.name.as_str());
                Some(self.class(c, name, start, true))
            }
            ExportDefaultDeclarationKind::Identifier(i) => {
                let mut s = self.symbol(SymbolKind::Const, "default", start, true);
                s.signature = format!("= {}", i.name);
                Some(s)
            }
            _ => Some(self.symbol(SymbolKind::Const, "default", start, true)),
        }
    }
}

pub fn extract(source: &str, path: &str) -> Extraction {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(Path::new(path)).unwrap_or_default();
    let parsed = Parser::new(&allocator, source, source_type).parse();
    let mut line_starts = vec![0];
    line_starts.extend(source.match_indices('\n').map(|(i, _)| i + 1));
    let ctx = Ctx {
        src: source,
        comments: &parsed.program.comments,
        line_starts,
    };
    let mut symbols = Vec::new();
    for statement in &parsed.program.body {
        match statement {
            Statement::ExportDeclaration(e) => {
                ctx.declaration(&e.declaration, e.span.start, &mut symbols)
            }
            Statement::ExportDefaultDeclaration(e) => {
                symbols.extend(ctx.default_export(&e.declaration, e.span.start))
            }
            _ => {}
        }
    }
    Extraction {
        symbols,
        parse_errors: parsed.diagnostics.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(symbols: &[Symbol]) -> Vec<(&str, SymbolKind)> {
        symbols.iter().map(|s| (s.name.as_str(), s.kind)).collect()
    }

    #[test]
    fn class_public_methods_only() {
        let src = r#"import x from "y";

/** A service.
 * More text. */
export abstract class Svc<T> extends Base<T> implements A, B<string> {
  #hidden = 1;
  constructor(private a: string) { super(); }
  /** Does a thing. */
  async run<U>(a: string, b?: number): Promise<U> { return null as any; }
  static make(): Svc<any> { return null as any; }
  private secret(): void {}
  protected guarded(): void {}
  public open(): void {}
  #priv(): void {}
  get size(): number { return 1; }
  abstract todo(): void;
}
"#;
        let out = extract(src, "a.ts");
        assert_eq!(out.parse_errors, 0);
        let c = &out.symbols[0];
        assert_eq!(c.kind, SymbolKind::Class);
        assert_eq!(c.name, "Svc");
        assert_eq!(c.line, 5);
        assert_eq!(c.doc.as_deref(), Some("A service."));
        assert_eq!(c.extends.as_deref(), Some("Base<T>"));
        assert_eq!(c.implements, vec!["A", "B<string>"]);
        let m: Vec<_> = c.members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(m, vec!["run", "make", "open", "get size", "todo"]);
        let run = &c.members[0];
        assert!(run.is_async && !run.is_static);
        assert_eq!(run.signature, "<U>(a: string, b?: number): Promise<U>");
        assert_eq!(run.doc.as_deref(), Some("Does a thing."));
        assert_eq!(run.line, 9);
        assert!(c.members[1].is_static);
        assert_eq!(c.members[1].signature, "(): Svc<any>");
    }

    #[test]
    fn interface_members() {
        let src = r#"export interface Opts extends Base, Other<string> {
  /** The id. */
  readonly id: string;
  name?: string;
  [key: string]: unknown;
  go(a: number): void;
  load?<T>(): Promise<T>;
}
"#;
        let out = extract(src, "a.ts");
        let i = &out.symbols[0];
        assert_eq!(i.kind, SymbolKind::Interface);
        assert_eq!(i.extends.as_deref(), Some("Base, Other<string>"));
        assert_eq!(i.members.len(), 5);
        let id = &i.members[0];
        assert_eq!((id.name.as_str(), id.signature.as_str()), ("id", "string"));
        assert!(id.readonly && !id.optional);
        assert_eq!(id.doc.as_deref(), Some("The id."));
        assert_eq!(id.line, 3);
        assert!(i.members[1].optional);
        assert_eq!(i.members[2].kind, MemberKind::Index);
        assert_eq!(i.members[2].name, "[key: string]");
        assert_eq!(i.members[2].signature, "unknown");
        assert_eq!(i.members[3].kind, MemberKind::Method);
        assert_eq!(i.members[3].signature, "(a: number): void");
        assert!(i.members[4].optional);
        assert_eq!(i.members[4].signature, "<T>(): Promise<T>");
    }

    #[test]
    fn functions_types_enums_consts() {
        let src = r#"export async function load(a: string): Promise<void> {}
export function sync(x: number) { return x; }
export const arrow = async (a: number): Promise<number> => a;
export const fe = function (a: string) { return a; };
export const LIMIT: number = 5;
export const plain = "x";
export type Id = string;
export enum Color { Red, Blue }
export const enum Flag { A }
const internal = 1;
function notExported() {}
export { internal };
"#;
        let out = extract(src, "a.ts");
        assert_eq!(
            names(&out.symbols),
            vec![
                ("load", SymbolKind::Function),
                ("sync", SymbolKind::Function),
                ("arrow", SymbolKind::Function),
                ("fe", SymbolKind::Function),
                ("LIMIT", SymbolKind::Const),
                ("plain", SymbolKind::Const),
                ("Id", SymbolKind::Type),
                ("Color", SymbolKind::Enum),
                ("Flag", SymbolKind::Enum),
            ]
        );
        assert!(out.symbols[0].is_async);
        assert_eq!(out.symbols[0].signature, "(a: string): Promise<void>");
        assert!(!out.symbols[1].is_async);
        assert!(out.symbols[2].is_async);
        assert_eq!(out.symbols[2].signature, "(a: number): Promise<number>");
        assert_eq!(out.symbols[4].signature, "number");
        assert_eq!(out.symbols[5].signature, "");
        assert_eq!(out.symbols[6].line, 7);
    }

    #[test]
    fn default_exports() {
        let f = extract("export default async function go(a: number) {}", "a.ts");
        assert_eq!(f.symbols[0].name, "go");
        assert!(f.symbols[0].is_default && f.symbols[0].is_async);

        let anon = extract("export default function (a: number): void {}", "a.ts");
        assert_eq!(anon.symbols[0].name, "default");
        assert_eq!(anon.symbols[0].signature, "(a: number): void");

        let c = extract("export default class Foo { run(): void {} }", "a.ts");
        assert_eq!(c.symbols[0].kind, SymbolKind::Class);
        assert_eq!(c.symbols[0].members.len(), 1);

        let arrow = extract("export default (a: string) => a;", "a.ts");
        assert_eq!(arrow.symbols[0].kind, SymbolKind::Function);
        assert!(arrow.symbols[0].is_default);

        let i = extract("export default interface Props { a: string }", "a.ts");
        assert_eq!(i.symbols[0].kind, SymbolKind::Interface);
        assert_eq!(i.symbols[0].members.len(), 1);

        let id = extract("const x = 1;\nexport default x;", "a.ts");
        assert_eq!(id.symbols[0].kind, SymbolKind::Const);
        assert_eq!(id.symbols[0].signature, "= x");
        assert_eq!(id.symbols[0].line, 2);

        let obj = extract("export default { a: 1 };", "a.ts");
        assert_eq!(obj.symbols[0].name, "default");
    }

    #[test]
    fn tsx_and_parse_errors() {
        let ok = extract("export const C = () => <div />;", "a.tsx");
        assert_eq!(ok.parse_errors, 0);
        assert_eq!(ok.symbols[0].kind, SymbolKind::Function);

        let bad = extract("export function (", "a.ts");
        assert!(bad.parse_errors > 0);
    }

    #[test]
    fn jsdoc_must_be_adjacent() {
        let src = "/** Detached. */\n\nconst x = 1;\nexport const y = 2;\n/** Doc. @param a */\nexport function f() {}\n/**\n * @internal\n */\nexport function g() {}\n";
        let out = extract(src, "a.ts");
        assert_eq!(out.symbols[0].doc, None);
        assert_eq!(out.symbols[1].doc.as_deref(), Some("Doc. @param a"));
        assert_eq!(out.symbols[2].doc, None);
    }
}
