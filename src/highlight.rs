//! Resaltado de sintaxis mínimo: un analizador por línea, sin expresiones
//! regulares ni gramáticas en memoria. Solo se ejecuta para lo visible.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Token {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    Tag,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lang {
    #[default]
    Plain,
    /// C, Java, Go, Rust, JS/TS, C#, Kotlin, Swift, PHP…
    CLike,
    Css,
    Sql,
    /// Python, shell, YAML, TOML, Ruby…
    Hash,
    Markup,
    Json,
}

impl Lang {
    pub fn from_path(path: &str) -> Self {
        let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        if matches!(name.as_str(), "dockerfile" | "makefile" | "gemfile" | ".gitignore" | ".env" | ".editorconfig") {
            return Self::Hash;
        }
        match name.rsplit_once('.').map_or("", |x| x.1) {
            "rs" | "go" | "c" | "h" | "cc" | "cpp" | "hpp" | "m" | "mm" | "java" | "kt" | "kts" | "swift" | "cs"
            | "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" | "php" | "dart" | "scala" | "gradle"
            | "proto" | "zig" => Self::CLike,
            "css" | "scss" | "sass" | "less" => Self::Css,
            "sql" => Self::Sql,
            "py" | "rb" | "sh" | "bash" | "zsh" | "fish" | "yml" | "yaml" | "toml" | "ini" | "conf" | "cfg" | "pl"
            | "r" | "tf" | "properties" | "ex" | "exs" => Self::Hash,
            "html" | "htm" | "xml" | "svg" | "vue" | "svelte" | "plist" | "xhtml" => Self::Markup,
            "json" | "jsonc" | "json5" | "lock" => Self::Json,
            _ => Self::Plain,
        }
    }

    pub fn has_block_comments(self) -> bool {
        matches!(self, Self::CLike | Self::Css | Self::Sql | Self::Markup)
    }

    fn block(self) -> (&'static str, &'static str) {
        if self == Self::Markup { ("<!--", "-->") } else { ("/*", "*/") }
    }

    fn line_comment(self) -> &'static [&'static str] {
        match self {
            Self::CLike | Self::Css => &["//"],
            Self::Sql => &["--"],
            Self::Hash => &["#"],
            _ => &[],
        }
    }

    fn is_keyword(self, w: &str) -> bool {
        match self {
            Self::CLike => CLIKE.binary_search(&w).is_ok(),
            Self::Hash => HASH.binary_search(&w).is_ok(),
            Self::Json => matches!(w, "true" | "false" | "null"),
            Self::Sql => w.len() <= 12 && SQL.binary_search(&w.to_ascii_lowercase().as_str()).is_ok(),
            _ => false,
        }
    }
}

// Ordenadas: se consultan con búsqueda binaria.
const CLIKE: &[&str] = &[
    "abstract", "as", "async", "await", "break", "case", "catch", "class", "const", "constructor", "continue", "crate",
    "declare", "default", "defer", "delete", "do", "dyn", "else", "enum", "export", "extends", "false", "final",
    "finally", "fn", "for", "from", "func", "function", "get", "go", "if", "impl", "implements", "import", "in",
    "instanceof", "interface", "is", "keyof", "let", "loop", "match", "mod", "move", "mut", "namespace", "new", "nil",
    "null", "of", "override", "package", "private", "protected", "pub", "public", "range", "readonly", "ref", "return",
    "satisfies", "select", "self", "set", "static", "struct", "super", "switch", "this", "throw", "throws", "trait",
    "true", "try", "type", "typeof", "undefined", "unsafe", "use", "val", "var", "void", "where", "while", "yield",
];
const HASH: &[&str] = &[
    "False", "None", "True", "and", "as", "async", "await", "break", "case", "class", "continue", "def", "do", "done",
    "elif", "else", "end", "esac", "except", "export", "false", "fi", "finally", "for", "from", "function", "global",
    "if", "import", "in", "is", "lambda", "local", "module", "not", "null", "or", "pass", "raise", "require", "return",
    "self", "then", "true", "try", "unless", "until", "while", "with", "yield",
];
const SQL: &[&str] = &[
    "add", "all", "alter", "and", "as", "asc", "begin", "between", "by", "case", "column", "commit", "constraint",
    "create", "database", "default", "delete", "desc", "distinct", "drop", "else", "end", "exists", "foreign", "from",
    "group", "having", "if", "in", "index", "inner", "insert", "into", "is", "join", "key", "left", "like", "limit",
    "not", "null", "on", "or", "order", "outer", "primary", "references", "right", "rollback", "select", "set",
    "table", "then", "transaction", "union", "unique", "update", "values", "view", "when", "where", "with",
];

fn ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

/// Recorre la línea y entrega los tramos con color, en orden y sin solaparse.
/// Devuelve si la línea termina dentro de un comentario de bloque.
pub fn scan(lang: Lang, line: &str, in_comment: bool, mut out: impl FnMut(Range<usize>, Token)) -> bool {
    if lang == Lang::Plain {
        return false;
    }
    let b = line.as_bytes();
    let (open, close) = lang.block();
    let blocks = lang.has_block_comments();
    let mut i = 0;
    if in_comment {
        match line.find(close) {
            Some(p) => {
                i = p + close.len();
                out(0..i, Token::Comment);
            }
            None => {
                out(0..b.len(), Token::Comment);
                return true;
            }
        }
    }
    let mut in_tag = false;
    while i < b.len() {
        let rest = &b[i..];
        if blocks && rest.starts_with(open.as_bytes()) {
            let from = i + open.len();
            // `i` siempre cae en límite de carácter: solo avanza por ASCII o identificadores completos.
            match line[from..].find(close) {
                Some(p) => {
                    let end = from + p + close.len();
                    out(i..end, Token::Comment);
                    i = end;
                    continue;
                }
                None => {
                    out(i..b.len(), Token::Comment);
                    return true;
                }
            }
        }
        // `#` y `//` solo abren comentario tras un espacio: evita romper URLs y colores.
        let spaced = i == 0 || b[i - 1].is_ascii_whitespace() || (lang != Lang::Hash && b[i - 1] != b':');
        if spaced && lang.line_comment().iter().any(|c| rest.starts_with(c.as_bytes())) {
            out(i..b.len(), Token::Comment);
            return false;
        }
        let c = b[i];
        if lang == Lang::Markup {
            if c == b'<' {
                in_tag = true;
                let mut e = i + 1;
                while e < b.len() && (ident(b[e]) || matches!(b[e], b'/' | b'-' | b':' | b'!' | b'?')) {
                    e += 1;
                }
                out(i..e, Token::Tag);
                i = e;
                continue;
            }
            if c == b'>' {
                in_tag = false;
                out(i..i + 1, Token::Tag);
                i += 1;
                continue;
            }
        }
        let quote = matches!(c, b'"' | b'\'') || (c == b'`' && lang == Lang::CLike);
        // En texto de HTML un apóstrofo no abre una cadena.
        if quote && (lang != Lang::Markup || in_tag) {
            let mut e = i + 1;
            while e < b.len() && b[e] != c {
                e += if b[e] == b'\\' { 2 } else { 1 };
            }
            let closed = e < b.len();
            let mut e = (e + 1).min(b.len());
            while !line.is_char_boundary(e) {
                e += 1;
            }
            // `'a` sin cierre es un lifetime de Rust o un apóstrofo, no una cadena.
            if closed || c != b'\'' {
                let key = lang == Lang::Json && line[e..].trim_start().starts_with(':');
                out(i..e, if key { Token::Type } else { Token::String });
                i = e;
            } else {
                i += 1;
            }
            continue;
        }
        if c.is_ascii_digit() {
            let mut e = i + 1;
            while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'.' || b[e] == b'_') {
                e += 1;
            }
            out(i..e, Token::Number);
            i = e;
            continue;
        }
        if ident(c) {
            let mut e = i + 1;
            while e < b.len() && (ident(b[e]) || (b[e] == b'-' && matches!(lang, Lang::Css | Lang::Markup))) {
                e += 1;
            }
            let w = &line[i..e];
            let next = b.get(e).copied();
            if lang.is_keyword(w) {
                out(i..e, Token::Keyword);
            } else if lang == Lang::Css && next == Some(b':') || lang == Lang::Markup && in_tag {
                out(i..e, Token::Type);
            } else if next == Some(b'(') {
                out(i..e, Token::Function);
            } else if lang == Lang::CLike && c.is_ascii_uppercase() {
                out(i..e, Token::Type);
            }
            i = e;
            continue;
        }
        i += 1;
    }
    false
}

pub fn ends_in_comment(lang: Lang, line: &str, start: bool) -> bool {
    // Atajo: sin marca de apertura ni de cierre el estado no cambia.
    let (open, close) = lang.block();
    if !line.contains(if start { close } else { open }) {
        return start;
    }
    scan(lang, line, start, |_, _| {})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(lang: Lang, s: &str) -> Vec<(&str, Token)> {
        let mut v = Vec::new();
        scan(lang, s, false, |r, t| v.push((&s[r], t)));
        v
    }

    #[test]
    fn keyword_tables_are_sorted() {
        for t in [CLIKE, HASH, SQL] {
            assert!(t.windows(2).all(|w| w[0] < w[1]), "{t:?}");
        }
    }

    #[test]
    fn typescript() {
        assert_eq!(
            tokens(Lang::CLike, "const x = foo('añ', 12); // fin"),
            [
                ("const", Token::Keyword),
                ("foo", Token::Function),
                ("'añ'", Token::String),
                ("12", Token::Number),
                ("// fin", Token::Comment)
            ]
        );
    }

    #[test]
    fn urls_and_lifetimes_are_not_comments_or_strings() {
        assert!(tokens(Lang::CLike, "https://x.y").iter().all(|t| t.1 != Token::Comment));
        assert!(tokens(Lang::CLike, "fn f<'a>(x: &'a str)").iter().all(|t| t.1 != Token::String || t.0 == "'a>(x: &'"));
    }

    #[test]
    fn block_comments_span_lines() {
        assert!(ends_in_comment(Lang::CLike, "a /* b", false));
        assert!(ends_in_comment(Lang::CLike, "sigue", true));
        assert!(!ends_in_comment(Lang::CLike, "fin */ b", true));
    }

    #[test]
    fn never_splits_characters() {
        for s in ["'\\é'", "\"\\ñ", "ñandú(1)", "<é a='ü'>", "`${á}`", "/* é"] {
            for l in [Lang::CLike, Lang::Css, Lang::Sql, Lang::Hash, Lang::Markup, Lang::Json] {
                scan(l, s, false, |r, _| assert!(s.is_char_boundary(r.start) && s.is_char_boundary(r.end)));
            }
        }
    }
}
