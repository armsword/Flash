//! A small, linear tokenizer for presentation. No language runtime, injected
//! markup or external highlighting scripts. Copy always reads the source text.
use super::control;
use maud::{Markup, html};

fn word_kind(word: &str, rest: &str) -> &'static str {
    match word {
        "fn" | "let" | "const" | "mut" | "var" | "function" | "func" | "def" | "class" | "impl"
        | "pub" | "struct" | "type" | "trait" | "enum" | "mod" | "match" | "use" | "import"
        | "from" | "export" | "in" | "for" | "while" | "loop" | "if" | "else" | "elif" | "case"
        | "switch" | "return" | "break" | "continue" | "do" | "where" | "as" | "new" | "async"
        | "await" | "try" | "catch" | "raise" | "throw" | "except" | "static" | "public"
        | "private" | "interface" | "package" | "defer" | "go" | "yield" | "move" | "super"
        | "self" | "true" | "false" | "null" | "True" | "False" | "None" => "keyword",
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" | "f32" | "f64" | "usize"
        | "isize" | "str" | "int" | "bool" | "string" | "number" | "void" | "char" | "double"
        | "float" => "type",
        _ if word.starts_with(|c: char| c.is_ascii_digit()) => "number",
        _ if rest.starts_with('(') || rest.starts_with("!(") => "function",
        _ if word.starts_with(|c: char| c.is_ascii_uppercase()) => "type",
        _ => "",
    }
}

fn token(text: &str, hash_comments: bool) -> (&'static str, &str) {
    let ch = text.chars().next().unwrap();
    if (hash_comments && ch == '#') || (!hash_comments && text.starts_with("//")) {
        return ("comment", text.split_once('\n').map_or(text, |v| v.0));
    }
    if matches!(ch, '"' | '\'' | '`') {
        let mut escaped = false;
        let mut end = 1;
        for next in text[1..].chars() {
            if next == '\n' {
                break;
            }
            end += next.len_utf8();
            if !escaped && next == ch {
                break;
            }
            escaped = !escaped && next == '\\';
        }
        return ("string", &text[..end]);
    }
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if word(ch) {
        let end = text.find(|c| !word(c)).unwrap_or(text.len());
        return (word_kind(&text[..end], &text[end..]), &text[..end]);
    }
    ("", &text[..ch.len_utf8()])
}

fn highlight(lang: &str, mut text: &str) -> Markup {
    let hash = matches!(
        lang,
        "python" | "py" | "sh" | "bash" | "shell" | "zsh" | "ruby" | "toml" | "yaml"
    );
    let slash = matches!(
        lang,
        "rust"
            | "rs"
            | "js"
            | "ts"
            | "typescript"
            | "javascript"
            | "json"
            | "java"
            | "go"
            | "c"
            | "cpp"
            | "c++"
            | "csharp"
            | "swift"
            | "tsx"
            | "jsx"
            | "kotlin"
    );
    if (!hash && !slash) || text.len() > 64 * 1024 {
        return html! {(text)};
    }
    let spans = std::iter::from_fn(|| {
        if text.is_empty() {
            return None;
        }
        let (kind, part) = token(text, hash);
        text = &text[part.len()..];
        Some((kind, part))
    });
    html! {
        @for (kind,s) in spans {
            @if kind.is_empty() {(s)}
            @else {span class=(kind) {(s)}}
        }
    }
}

pub(super) fn block(info: &str, text: &str) -> Markup {
    let lang = info
        .split_whitespace()
        .next()
        .filter(|name| {
            name.len() <= 32
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+-#_.".contains(c))
        })
        .unwrap_or("text")
        .to_ascii_lowercase();
    html! {
        .snippet {
            .code-bar data-language=(lang) { (control("copy","copy","复制代码")) }
            pre { code {(highlight(&lang,text))} }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens_are_lossless_and_markup_is_inert() {
        let mut text = "fn main() {\n    println!(\"你好 🏔\"); // </script>\n}\n";
        let expected = text;
        let mut copy = String::new();
        while !text.is_empty() {
            let (_, part) = token(text, false);
            assert!(!part.is_empty());
            copy.push_str(part);
            text = &text[part.len()..];
        }
        assert_eq!(copy, expected);
        let markup = block("rust title=\"evil\"", expected).into_string();
        assert!(markup.contains("class=\"keyword\""));
        assert!(!markup.contains("evil") && !markup.contains("</script>"));
    }
}
