//! Contract projections: mask comments and literals before matching live code.
use anyhow::{Context, Result, ensure};
use regex::Regex;
use rustc_lexer::{LiteralKind as L, TokenKind as K};
use std::sync::LazyLock;
use syn::{Attribute, Meta, Token, parse::Parser, punctuated::Punctuated};

type Predicates = Punctuated<Meta, Token![,]>;

fn requires_test(pred: &Meta) -> bool {
    match pred {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => {
            let Ok(args) = list.parse_args_with(Predicates::parse_terminated) else {
                return false;
            };
            if list.path.is_ident("all") {
                args.iter().any(requires_test)
            } else {
                !args.is_empty() && args.iter().all(requires_test)
            }
        }
        _ => false,
    }
}

fn test_only(attr: &Attribute) -> bool {
    matches!(attr.style, syn::AttrStyle::Outer)
        && attr.path().is_ident("cfg")
        && attr
            .parse_args_with(Predicates::parse_terminated)
            .is_ok_and(|args| args.len() == 1 && requires_test(&args[0]))
}

pub fn tokens(s: &str) -> impl Iterator<Item = (usize, K, &str)> {
    let mut pos = 0;
    std::iter::from_fn(move || {
        let i = pos;
        let rest = &s[i..];
        if rest.is_empty() {
            return None;
        }
        // This lexer predates C strings. Tokenize the quoted portion as a
        // string, retaining the prefix in the original byte range.
        let prefix = usize::from(
            rest.starts_with("c\"")
                || rest.starts_with("cr") && rest[2..].trim_start_matches('#').starts_with('"'),
        );
        let token = rustc_lexer::first_token(&rest[prefix..]);
        pos += prefix + token.len;
        Some((i, token.kind, &s[i..pos]))
    })
}

pub fn masked(src: &str) -> String {
    let mut out = src.as_bytes().to_vec();
    for (i, k, s) in tokens(src) {
        let string = matches!(
            k,
            K::Literal {
                kind: L::Str { .. }
                    | L::RawStr { .. }
                    | L::ByteStr { .. }
                    | L::RawByteStr { .. }
                    | L::Char { .. }
                    | L::Byte { .. },
                ..
            }
        );
        if string || matches!(k, K::LineComment | K::BlockComment { .. }) {
            for c in &mut out[i..i + s.len()] {
                if *c != b'\n' {
                    *c = b' ';
                }
            }
        }
    }
    String::from_utf8(out).unwrap()
}

fn end(s: &str, start: usize) -> usize {
    let open = s.as_bytes()[start];
    let close = match open {
        b'{' => b'}',
        b'(' => b')',
        b'[' => b']',
        _ => return start + 1,
    };
    let mut depth = 0;
    for (i, &c) in s.as_bytes().iter().enumerate().skip(start) {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
    }
    s.len()
}

// A cfg may be attached to a field or expression. Remove only complete test
// items/statements, never production code after an ambiguous fragment.
pub fn without_tests(src: &str) -> String {
    static TEST_FN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*fn\s+(?:r#)?\w+\s*\(").unwrap());
    let mut s = masked(src);
    let mut pos = 0;
    let mut spans = Vec::new();
    for (start, _) in s.match_indices('#') {
        if start < pos {
            continue;
        }
        let tail = s[start + 1..].trim_start();
        let tail = tail.strip_prefix('!').unwrap_or(tail).trim_start();
        if !tail.starts_with('[') {
            continue;
        }
        pos = end(&s, s.len() - tail.len());
        let Ok(attrs) = Attribute::parse_outer.parse_str(&src[start..pos]) else {
            continue;
        };
        let Some(attr) = attrs.first() else { continue };
        let test = matches!(&attr.meta, Meta::Path(p) if p.is_ident("test"));
        if !(test || test_only(attr)) {
            continue;
        }
        let Some(open) = s[pos..].find(['{', '}', ';']) else {
            continue;
        };
        let mut stop = end(&s, pos + open);
        // Property-test macros can have non-Rust parameter lists.
        let header = &s[pos..=pos + open];
        let test_fn = test
            && TEST_FN
                .find(header)
                .is_some_and(|f| header[end(header, f.end() - 1)..].trim() == "{");
        if !test_fn && syn::parse_str::<syn::Stmt>(&src[start..stop]).is_err() {
            if !s[stop..].starts_with(';')
                || syn::parse_str::<syn::Stmt>(&src[start..=stop]).is_err()
            {
                continue;
            }
            stop += 1;
        }
        spans.push(start..stop);
        pos = stop;
    }
    for span in spans.into_iter().rev() {
        s.replace_range(span, " ");
    }
    s
}

pub fn compact(s: &str) -> String {
    s.split_whitespace().collect()
}

pub fn function<'a>(src: &'a str, name: &str) -> Result<&'a str> {
    static FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bfn\s+(\w+)\s*(?:<[^;{}]*?>\s*)?\([^;{}]*?\)[^;{}]*\{").unwrap()
    });
    let captures = FUNCTION
        .captures_iter(src)
        .find(|c| &c[1] == name)
        .with_context(|| format!("missing function {name}"))?;
    let signature = captures.get(0).unwrap();
    Ok(&src[signature.start()..end(src, signature.end() - 1)])
}

pub fn require(s: &str, label: &str, list: &[&str]) -> Result<()> {
    let c = compact(s);
    for needle in list {
        ensure!(c.contains(needle), "{label}: missing {needle}");
    }
    Ok(())
}

#[test]
fn only_live_function_bodies_can_satisfy_a_contract() -> Result<()> {
    let src = without_tests(
        r##"
        #[cfg(all(test, feature = "sdl"))] mod checks { fn push() { fake(); } }
        #[test] fn push() { fake(); }
        fn push() { /* } fake(); */ let _ = r#"} fake();"#; if ok { real(); } }
        fn other() { fake(); }
    "##,
    );
    let body = function(&src, "push")?;
    require(body, "nested", &["real();"])?;
    assert!(require(body, "decoy", &["fake();"]).is_err());
    Ok(())
}
