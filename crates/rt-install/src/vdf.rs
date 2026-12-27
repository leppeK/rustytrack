//! Parser for Valve's KeyValues text format (`libraryfolders.vdf`,
//! `appmanifest_*.acf`). Supports quoted and bare tokens, `{}` blocks, `//`
//! comments and the escapes `\\ \" \n \t`.

use rt_core::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Str(String),
    Map(Vec<(String, Node)>),
}

impl Node {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Node::Str(s) => Some(s),
            Node::Map(_) => None,
        }
    }

    pub fn as_map(&self) -> Option<&[(String, Node)]> {
        match self {
            Node::Map(m) => Some(m),
            Node::Str(_) => None,
        }
    }
}

/// Case-insensitive lookup of the first entry named `key`.
pub fn get<'a>(entries: &'a [(String, Node)], key: &str) -> Option<&'a Node> {
    entries
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

pub fn get_str<'a>(entries: &'a [(String, Node)], key: &str) -> Option<&'a str> {
    get(entries, key).and_then(Node::as_str)
}

#[derive(Debug, PartialEq, Eq)]
enum Tok {
    Str(String),
    Open,
    Close,
}

fn bad(msg: &str) -> Error {
    Error::Config(format!("vdf: {msg}"))
}

fn tokenize(text: &str) -> Result<Vec<Tok>> {
    let mut toks = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let rest = &text[pos..];
        let c = rest.chars().next().unwrap_or_default();
        if c.is_whitespace() {
            pos += c.len_utf8();
        } else if rest.starts_with("//") {
            pos += rest.find('\n').map_or(rest.len(), |i| i + 1);
        } else if c == '{' || c == '}' {
            toks.push(if c == '{' { Tok::Open } else { Tok::Close });
            pos += 1;
        } else if c == '"' {
            let mut s = String::new();
            let mut chars = rest[1..].char_indices();
            let end = loop {
                match chars.next() {
                    None => return Err(bad("unterminated string")),
                    Some((i, '"')) => break i + 2,
                    Some((_, '\\')) => match chars.next() {
                        Some((_, 'n')) => s.push('\n'),
                        Some((_, 't')) => s.push('\t'),
                        Some((_, e)) => s.push(e),
                        None => return Err(bad("unterminated escape")),
                    },
                    Some((_, ch)) => s.push(ch),
                }
            };
            toks.push(Tok::Str(s));
            pos += end;
        } else {
            let len = rest
                .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '{' | '}'))
                .unwrap_or(rest.len());
            toks.push(Tok::Str(rest[..len].to_string()));
            pos += len;
        }
    }
    Ok(toks)
}

fn parse_entries(toks: &[Tok], pos: &mut usize, nested: bool) -> Result<Vec<(String, Node)>> {
    let mut out = Vec::new();
    loop {
        match toks.get(*pos) {
            None if nested => return Err(bad("missing '}'")),
            None => return Ok(out),
            Some(Tok::Close) if nested => {
                *pos += 1;
                return Ok(out);
            }
            Some(Tok::Close | Tok::Open) => return Err(bad("unexpected brace")),
            Some(Tok::Str(key)) => {
                let value = match toks.get(*pos + 1) {
                    Some(Tok::Open) => {
                        *pos += 2;
                        Node::Map(parse_entries(toks, pos, true)?)
                    }
                    Some(Tok::Str(v)) => {
                        *pos += 2;
                        Node::Str(v.clone())
                    }
                    _ => return Err(bad("key without value")),
                };
                out.push((key.clone(), value));
            }
        }
    }
}

/// Parses a KeyValues document into its top-level entries.
pub fn parse(text: &str) -> Result<Vec<(String, Node)>> {
    let toks = tokenize(text)?;
    let mut pos = 0;
    parse_entries(&toks, &mut pos, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_blocks_comments_and_escapes() {
        let text = r#"
// a comment
"AppState"
{
	"appid"		"236390"
	"name"		"War \"Thunder\""
	"path"		"C:\\Games"
	"StateFlags"	"4"
	"Nested"
	{
		"x"	"1"
	}
}
"#;
        let top = parse(text).unwrap();
        assert_eq!(top.len(), 1);
        let app = top[0].1.as_map().unwrap();
        assert_eq!(get_str(app, "APPID"), Some("236390"));
        assert_eq!(get_str(app, "name"), Some("War \"Thunder\""));
        assert_eq!(get_str(app, "path"), Some("C:\\Games"));
        let nested = get(app, "nested").unwrap().as_map().unwrap();
        assert_eq!(get_str(nested, "x"), Some("1"));
    }

    #[test]
    fn parses_bare_tokens() {
        let top = parse("key value\nblock { a b }").unwrap();
        assert_eq!(top[0], ("key".into(), Node::Str("value".into())));
        assert_eq!(get_str(top[1].1.as_map().unwrap(), "a"), Some("b"));
    }

    #[test]
    fn rejects_malformed_input() {
        assert!(parse("\"a\" {").is_err());
        assert!(parse("\"a\" \"b").is_err());
        assert!(parse("\"a\"").is_err());
        assert!(parse("}").is_err());
    }
}
