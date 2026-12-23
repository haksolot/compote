//! The text of `project.pbxproj`: an OpenStep property list, read and written.

use std::collections::BTreeMap;

use anyhow::{Result, bail};

pub type Dict = BTreeMap<String, Node>;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    String(String),
    Array(Vec<Node>),
    Dict(Dict),
}

impl Node {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Node::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Node]> {
        match self {
            Node::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Node::Dict(dict) => Some(dict),
            _ => None,
        }
    }
}

impl From<&str> for Node {
    fn from(s: &str) -> Self {
        Node::String(s.to_owned())
    }
}

impl From<String> for Node {
    fn from(s: String) -> Self {
        Node::String(s)
    }
}

pub fn parse(text: &str) -> Result<Node> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        at: 0,
    };
    let node = parser.node()?;
    parser.skip_space()?;
    if parser.at != parser.chars.len() {
        return parser.fail("unexpected text after the end");
    }
    Ok(node)
}

struct Parser {
    chars: Vec<char>,
    at: usize,
}

fn is_bare(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '$' | ':' | '-' | '+' | '@' | '~')
}

impl Parser {
    fn fail<T>(&self, message: &str) -> Result<T> {
        let line = 1 + self.chars[..self.at.min(self.chars.len())]
            .iter()
            .filter(|c| **c == '\n')
            .count();
        bail!("line {line}: {message}")
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn starts(&self, a: char, b: char) -> bool {
        self.peek() == Some(a) && self.chars.get(self.at + 1) == Some(&b)
    }

    fn skip_space(&mut self) -> Result<()> {
        loop {
            if self
                .peek()
                .is_some_and(|c| c.is_whitespace() || c == '\u{feff}')
            {
                self.at += 1;
            } else if self.starts('/', '/') {
                while self.peek().is_some_and(|c| c != '\n') {
                    self.at += 1;
                }
            } else if self.starts('/', '*') {
                self.at += 2;
                while !self.starts('*', '/') {
                    if self.peek().is_none() {
                        return self.fail("comment without an end");
                    }
                    self.at += 1;
                }
                self.at += 2;
            } else {
                return Ok(());
            }
        }
    }

    fn expect(&mut self, c: char) -> Result<()> {
        self.skip_space()?;
        if self.peek() != Some(c) {
            return self.fail(&format!("expected '{c}'"));
        }
        self.at += 1;
        Ok(())
    }

    fn node(&mut self) -> Result<Node> {
        self.skip_space()?;
        match self.peek() {
            Some('{') => {
                self.at += 1;
                let mut dict = Dict::new();
                loop {
                    self.skip_space()?;
                    if self.peek() == Some('}') {
                        self.at += 1;
                        return Ok(Node::Dict(dict));
                    }
                    let key = self.string()?;
                    self.expect('=')?;
                    let value = self.node()?;
                    self.expect(';')?;
                    dict.insert(key, value);
                }
            }
            Some('(') => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_space()?;
                    if self.peek() == Some(')') {
                        self.at += 1;
                        return Ok(Node::Array(items));
                    }
                    items.push(self.node()?);
                    self.skip_space()?;
                    match self.peek() {
                        Some(',') => self.at += 1,
                        Some(')') => {}
                        _ => return self.fail("expected ',' or ')'"),
                    }
                }
            }
            _ => self.string().map(Node::String),
        }
    }

    fn string(&mut self) -> Result<String> {
        self.skip_space()?;
        let Some(first) = self.peek() else {
            return self.fail("unexpected end of the file");
        };
        if first != '"' && first != '\'' {
            let start = self.at;
            while self.peek().is_some_and(is_bare) {
                self.at += 1;
            }
            if start == self.at {
                return self.fail(&format!("unexpected '{first}'"));
            }
            return Ok(self.chars[start..self.at].iter().collect());
        }
        self.at += 1;
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else {
                return self.fail("string without an end");
            };
            self.at += 1;
            if c == first {
                return Ok(out);
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            let Some(escaped) = self.peek() else {
                return self.fail("string without an end");
            };
            self.at += 1;
            match escaped {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'a' => out.push('\u{7}'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'v' => out.push('\u{b}'),
                'U' => {
                    let digits: String = self.chars[self.at..].iter().take(4).collect();
                    let value = u32::from_str_radix(&digits, 16)
                        .ok()
                        .and_then(char::from_u32);
                    let Some(value) = value.filter(|_| digits.len() == 4) else {
                        return self.fail("invalid \\U escape");
                    };
                    self.at += 4;
                    out.push(value);
                }
                other => out.push(other),
            }
        }
    }
}

/// Writes `root` as Xcode does: tabs, one key per line, strings quoted when they need it.
pub fn write(root: &Dict) -> String {
    let mut out = String::from("// !$*UTF8*$!\n");
    write_dict(root, 0, &mut out);
    out.push('\n');
    out
}

fn write_dict(dict: &Dict, depth: usize, out: &mut String) {
    out.push_str("{\n");
    let indent = "\t".repeat(depth + 1);
    // Xcode writes an object's isa first.
    let isa = dict.get_key_value("isa");
    for (key, value) in isa
        .into_iter()
        .chain(dict.iter().filter(|(k, _)| *k != "isa"))
    {
        out.push_str(&indent);
        out.push_str(&quoted(key));
        out.push_str(" = ");
        write_node(value, depth + 1, out);
        out.push_str(";\n");
    }
    out.push_str(&"\t".repeat(depth));
    out.push('}');
}

fn write_node(node: &Node, depth: usize, out: &mut String) {
    match node {
        Node::String(s) => out.push_str(&quoted(s)),
        Node::Array(items) => {
            out.push_str("(\n");
            for item in items {
                out.push_str(&"\t".repeat(depth + 1));
                write_node(item, depth + 1, out);
                out.push_str(",\n");
            }
            out.push_str(&"\t".repeat(depth));
            out.push(')');
        }
        Node::Dict(dict) => write_dict(dict, depth, out),
    }
}

fn quoted(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/');
    if !s.is_empty() && s.chars().all(plain) && !s.contains("//") {
        return s.to_owned();
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_xcode_writes() {
        let node = parse(
            "// !$*UTF8*$!\n{\n\tarchiveVersion = 1;\n\tobjects = {\n/* Begin X */\n\t\tA1 /* a.swift */ = {isa = PBXFileReference; path = \"a \\\"b\\\"\\n.swift\"; sourceTree = \"<group>\"; };\n\t};\n\tlist = (one, \"two three\", );\n\tempty = ();\n}\n",
        )
        .unwrap();
        let root = node.as_dict().unwrap();
        assert_eq!(root["archiveVersion"].as_str(), Some("1"));
        let file = root["objects"].as_dict().unwrap()["A1"].as_dict().unwrap();
        assert_eq!(file["path"].as_str(), Some("a \"b\"\n.swift"));
        assert_eq!(root["list"].as_array().unwrap().len(), 2);
        assert!(root["empty"].as_array().unwrap().is_empty());
    }

    #[test]
    fn says_on_which_line_it_stopped() {
        let error = parse("{\n a = 1;\n b = ;\n}").unwrap_err().to_string();
        assert_eq!(error, "line 3: unexpected ';'");
        assert!(parse("{ a = \"x").is_err());
        assert!(parse("{ a = 1; } b").is_err());
    }

    #[test]
    fn writes_what_it_reads() {
        let text =
            "{ isa = X; \"a b\" = (\"$(inherited)\", c/d.e, \"\", \"q\\\"\\\\\\n\"); d = { }; }";
        let node = parse(text).unwrap();
        let written = write(node.as_dict().unwrap());
        assert!(written.starts_with("// !$*UTF8*$!\n{\n\tisa = X;\n"));
        assert_eq!(parse(&written).unwrap(), node);
    }
}
