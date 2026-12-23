//! Xcode build settings: layers of assignments, xcconfig files, conditions and expansion.
//!
//! A setting is a stack of assignments, from the defaults up to the target's own. Its value is
//! the topmost one, in which `$(inherited)`, or the setting's own name, stands for the value
//! below. Assignments whose conditions (`[sdk=iphoneos*]`) don't match are never stacked.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::pbxproj::{Dict, Node};
use crate::build::infoplist::{c99_identifier, rfc1034_identifier};

/// What conditions are matched against.
#[derive(Debug, Clone)]
pub struct Scope {
    /// `iphoneos27.3`
    pub sdk: String,
    pub arch: String,
    pub configuration: String,
}

#[derive(Debug, Clone)]
pub struct Settings {
    scope: Scope,
    values: BTreeMap<String, Vec<String>>,
    /// Settings the project itself assigns, as opposed to defaults.
    assigned: Vec<String>,
}

/// Settings whose value is one string even where a list is asked for: a path with a space in
/// it stays one item.
const SINGLE: &[&str] = &[
    "SRCROOT",
    "SOURCE_ROOT",
    "PROJECT_DIR",
    "PROJECT_FILE_PATH",
    "BUILT_PRODUCTS_DIR",
    "CONFIGURATION_BUILD_DIR",
    "TARGET_BUILD_DIR",
    "BUILD_DIR",
    "BUILD_ROOT",
    "SYMROOT",
    "OBJROOT",
    "SDKROOT",
    "DERIVED_FILE_DIR",
    "DERIVED_FILES_DIR",
    "DERIVED_SOURCES_DIR",
    "TARGET_TEMP_DIR",
    "PROJECT_TEMP_DIR",
    "TARGET_NAME",
    "TARGETNAME",
    "PROJECT_NAME",
    "PRODUCT_NAME",
    "DEVELOPER_DIR",
    "PLATFORM_DIR",
];

impl Settings {
    pub fn new(scope: Scope) -> Self {
        Self {
            scope,
            values: BTreeMap::new(),
            assigned: Vec::new(),
        }
    }

    /// Stacks a value compote gives.
    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        self.values
            .entry(name.to_owned())
            .or_default()
            .push(value.into());
    }

    /// Stacks an assignment of the project: `NAME[sdk=iphone*]`, when its conditions match.
    pub fn assign(&mut self, key: &str, value: &str) {
        let (name, conditions) = split_conditions(key);
        if !conditions.iter().all(|(k, v)| self.matches(k, v)) {
            return;
        }
        if !self.assigned.iter().any(|n| n == name) {
            self.assigned.push(name.to_owned());
        }
        self.set(name, value);
    }

    fn matches(&self, kind: &str, pattern: &str) -> bool {
        match kind {
            "sdk" => glob(pattern, &self.scope.sdk),
            "arch" => glob(pattern, &self.scope.arch),
            "config" => glob(pattern, &self.scope.configuration),
            "variant" => glob(pattern, "normal"),
            _ => false,
        }
    }

    /// Stacks a `buildSettings` dictionary: unconditional assignments first, so that a
    /// conditional one wins over them.
    pub fn assign_all(&mut self, table: &Dict) -> Result<()> {
        for conditional in [false, true] {
            for (key, value) in table.iter().filter(|(k, _)| k.contains('[') == conditional) {
                let value = match value {
                    Node::String(s) => s.clone(),
                    Node::Array(items) => items
                        .iter()
                        .map(|item| item.as_str().unwrap_or_default())
                        .collect::<Vec<_>>()
                        .join(" "),
                    Node::Dict(_) => bail!("Build setting {key} is a dictionary"),
                };
                self.assign(key, &value);
            }
        }
        Ok(())
    }

    /// Stacks an xcconfig file and what it includes.
    pub fn assign_xcconfig(&mut self, path: &Path) -> Result<()> {
        self.xcconfig(path, &mut Vec::new())
    }

    fn xcconfig(&mut self, path: &Path, including: &mut Vec<PathBuf>) -> Result<()> {
        if including.iter().any(|p| p == path) {
            bail!("{} includes itself", path.display());
        }
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Could not read {}", path.display()))?;
        including.push(path.to_owned());
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim_start_matches('\u{feff}');
            let line = line.find("//").map_or(line, |at| &line[..at]).trim();
            let place = || format!("{}:{}", path.display(), index + 1);
            if line.is_empty() {
                continue;
            }
            // An include's path can hold "//" no more than Xcode allows.
            if let Some(rest) = line.strip_prefix("#include") {
                let (optional, rest) = match rest.strip_prefix('?') {
                    Some(rest) => (true, rest),
                    None => (false, rest),
                };
                let name = rest.trim().trim_matches('"');
                let included = path.parent().unwrap_or(Path::new(".")).join(name);
                if optional && !included.is_file() {
                    continue;
                }
                self.xcconfig(&included, including)
                    .with_context(|| format!("{}: could not include \"{name}\"", place()))?;
                continue;
            }
            let Some((key, value)) = split_assignment(line) else {
                bail!("{}: expected NAME = value", place());
            };
            self.assign(key, value.trim().trim_end_matches(';').trim_end());
        }
        including.pop();
        Ok(())
    }

    /// The expanded value, `None` when nothing assigns it.
    pub fn get(&self, name: &str) -> Option<String> {
        let depth = self.values.get(name)?.len();
        Some(self.value(name, depth, 0))
    }

    /// The expanded value, `""` when nothing assigns it.
    pub fn string(&self, name: &str) -> String {
        self.get(name).unwrap_or_default()
    }

    pub fn bool(&self, name: &str) -> bool {
        is_yes(&self.string(name))
    }

    /// The value as a list, split at spaces outside quotes.
    pub fn list(&self, name: &str) -> Vec<String> {
        let depth = self.values.get(name).map_or(0, Vec::len);
        let mut out = Vec::new();
        self.items(name, depth, 0, &mut out);
        out
    }

    /// Expands the settings `text` refers to.
    pub fn expand(&self, text: &str) -> String {
        self.expand_in(text, "", 0, 0)
    }

    /// Settings the project assigns.
    pub fn assigned(&self) -> impl Iterator<Item = &str> {
        self.assigned.iter().map(String::as_str)
    }

    /// Every setting with its value, for the environment of a script.
    pub fn all(&self) -> impl Iterator<Item = (&str, String)> {
        self.values
            .keys()
            .map(|name| (name.as_str(), self.string(name)))
    }

    /// `name`'s value as its `depth` lowest assignments make it.
    fn value(&self, name: &str, depth: usize, level: usize) -> String {
        match self.values.get(name) {
            Some(stack) if depth > 0 && level < 32 => {
                self.expand_in(&stack[depth - 1], name, depth - 1, level + 1)
            }
            _ => String::new(),
        }
    }

    fn items(&self, name: &str, depth: usize, level: usize, out: &mut Vec<String>) {
        let Some(stack) = self.values.get(name) else {
            return;
        };
        if depth == 0 || level >= 32 {
            return;
        }
        for (token, quoted) in split_list(&stack[depth - 1]) {
            // A reference alone gives all the items of what it refers to.
            let reference = (!quoted)
                .then(|| whole_reference(&token))
                .flatten()
                .map(|n| self.expand_in(n, name, depth - 1, level + 1))
                .filter(|n| !n.contains(':') && !SINGLE.contains(&n.as_str()));
            match reference {
                Some(n) if n == "inherited" || n == name => {
                    self.items(name, depth - 1, level + 1, out);
                }
                Some(n) => {
                    let depth = self.values.get(&n).map_or(0, Vec::len);
                    self.items(&n, depth, level + 1, out);
                }
                None => {
                    let item = self.expand_in(&token, name, depth - 1, level + 1);
                    if !item.is_empty() {
                        out.push(item);
                    }
                }
            }
        }
    }

    /// Expands `text`, the value of `own`, whose lower assignments are the first `below`.
    fn expand_in(&self, text: &str, own: &str, below: usize, level: usize) -> String {
        if !text.contains('$') || level >= 32 {
            return text.to_owned();
        }
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let Some((inner, after)) = reference(&rest[at..]) else {
                out.push('$');
                rest = &rest[at + 1..];
                continue;
            };
            rest = after;
            let inner = self.expand_in(inner, own, below, level + 1);
            let mut parts = inner.split(':');
            let name = parts.next().unwrap_or_default();
            let mut value = if name == "inherited" || name == own {
                self.value(own, below, level + 1)
            } else {
                let depth = self.values.get(name).map_or(0, Vec::len);
                self.value(name, depth, level + 1)
            };
            for operator in parts {
                value = apply(operator, value);
            }
            out.push_str(&value);
        }
        out.push_str(rest);
        out
    }
}

pub fn is_yes(value: &str) -> bool {
    matches!(value, "YES" | "yes" | "Yes" | "true" | "TRUE" | "1")
}

/// The inside of the reference `text` starts with, `$(...)` or `${...}`, and what follows it.
fn reference(text: &str) -> Option<(&str, &str)> {
    let (open, close) = match text.as_bytes().get(1)? {
        b'(' => ('(', ')'),
        b'{' => ('{', '}'),
        _ => return None,
    };
    let mut level = 0;
    for (at, c) in text.char_indices().skip(1) {
        if c == open {
            level += 1;
        } else if c == close {
            level -= 1;
            if level == 0 {
                return Some((&text[2..at], &text[at + 1..]));
            }
        }
    }
    None
}

fn whole_reference(token: &str) -> Option<&str> {
    let (inner, after) = token.starts_with('$').then(|| reference(token)).flatten()?;
    after.is_empty().then_some(inner)
}

fn apply(operator: &str, value: String) -> String {
    let path = Path::new(&value);
    let text = |s: Option<&std::ffi::OsStr>| s.and_then(|s| s.to_str()).unwrap_or("").to_owned();
    if let Some(default) = operator.strip_prefix("default=") {
        return if value.is_empty() {
            default.to_owned()
        } else {
            value
        };
    }
    match operator {
        "rfc1034identifier" => rfc1034_identifier(&value),
        "c99extidentifier" | "identifier" => c99_identifier(&value),
        "lower" => value.to_lowercase(),
        "upper" => value.to_uppercase(),
        "file" => text(path.file_name()),
        "base" => text(path.file_stem()),
        "suffix" => match text(path.extension()) {
            s if s.is_empty() => s,
            s => format!(".{s}"),
        },
        "dir" => match path.parent().and_then(Path::to_str) {
            Some("") | None => "./".to_owned(),
            Some(p) => format!("{p}/"),
        },
        "quote" => value.replace('\\', "\\\\").replace(' ', "\\ "),
        _ => value,
    }
}

/// Splits a list at spaces, outside quotes and references. The flag tells a quoted item.
fn split_list(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut item = String::new();
    let (mut started, mut was_quoted) = (false, false);
    let mut quote = None;
    let mut parentheses = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek().is_some() => {
                item.push(chars.next().unwrap_or_default());
                started = true;
            }
            '"' | '\'' if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => {
                quote = Some(c);
                started = true;
                was_quoted = true;
            }
            c if c.is_whitespace() && quote.is_none() && parentheses == 0 => {
                if started {
                    out.push((std::mem::take(&mut item), was_quoted));
                }
                started = false;
                was_quoted = false;
            }
            c => {
                if c == '(' && (parentheses > 0 || item.ends_with('$')) {
                    parentheses += 1;
                } else if c == ')' {
                    parentheses = parentheses.saturating_sub(1);
                }
                item.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push((item, was_quoted));
    }
    out
}

/// `NAME[sdk=a][arch=b]` or `NAME[sdk=a,arch=b]` as the name and its conditions.
fn split_conditions(key: &str) -> (&str, Vec<(&str, &str)>) {
    let Some(at) = key.find('[') else {
        return (key.trim(), Vec::new());
    };
    let conditions = key[at..]
        .split(['[', ']', ','])
        .filter_map(|c| c.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    (key[..at].trim(), conditions)
}

/// Splits at the `=` outside brackets.
fn split_assignment(line: &str) -> Option<(&str, &str)> {
    let mut brackets = 0;
    for (at, c) in line.char_indices() {
        match c {
            '[' => brackets += 1,
            ']' => brackets -= 1,
            '=' if brackets == 0 => {
                let key = line[..at].trim();
                return (!key.is_empty()).then_some((key, &line[at + 1..]));
            }
            _ => {}
        }
    }
    None
}

/// Shell-style matching with `*` and `?`.
pub fn glob(pattern: &str, text: &str) -> bool {
    fn go(p: &[char], t: &[char]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some(('*', rest)) => (0..=t.len()).any(|n| go(rest, &t[n..])),
            Some(('?', rest)) => !t.is_empty() && go(rest, &t[1..]),
            Some((c, rest)) => t.first() == Some(c) && go(rest, &t[1..]),
        }
    }
    let chars = |s: &str| s.chars().collect::<Vec<_>>();
    go(&chars(pattern), &chars(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings::new(Scope {
            sdk: "iphoneos27.3".into(),
            arch: "arm64".into(),
            configuration: "Debug".into(),
        })
    }

    #[test]
    fn inherits_from_the_level_below() {
        let mut s = settings();
        s.set("FLAGS", "-a");
        s.assign("FLAGS", "$(inherited) -b");
        s.assign("FLAGS[sdk=iphone*]", "$(FLAGS) -c");
        s.assign("FLAGS[sdk=macosx*]", "-never");
        s.assign("FLAGS[arch=x86_64]", "-never");
        assert_eq!(s.string("FLAGS"), "-a -b -c");
        assert_eq!(s.list("FLAGS"), ["-a", "-b", "-c"]);
        assert_eq!(s.string("MISSING"), "");
    }

    #[test]
    fn expands_names_operators_and_nested_references() {
        let mut s = settings();
        s.set("TARGET_NAME", "My App");
        s.set("PRODUCT_NAME", "$(TARGET_NAME)");
        s.set("MODULE", "$(PRODUCT_NAME:c99extidentifier)");
        s.set("ID", "com.example.${PRODUCT_NAME:rfc1034identifier}");
        s.set("WHICH", "NAME");
        s.set("NESTED", "$(PRODUCT_$(WHICH))");
        s.set("DEFAULTED", "$(NOTHING:default=x)");
        s.set("LOOP", "$(LOOP2)");
        s.set("LOOP2", "$(LOOP)");
        assert_eq!(s.string("MODULE"), "My_App");
        assert_eq!(s.string("ID"), "com.example.My-App");
        assert_eq!(s.string("NESTED"), "My App");
        assert_eq!(s.string("DEFAULTED"), "x");
        assert_eq!(s.string("LOOP"), "");
        assert_eq!(s.expand("costs $5 $(MODULE)"), "costs $5 My_App");
    }

    #[test]
    fn lists_keep_quoted_items_and_paths_whole() {
        let mut s = settings();
        s.set("SRCROOT", "C:/My Projects/App");
        s.set("BASE", "one two");
        s.set(
            "PATHS",
            "$(SRCROOT)/include \"$(SRCROOT)/other dir\" $(BASE) $(SRCROOT) a\\ b",
        );
        assert_eq!(
            s.list("PATHS"),
            [
                "C:/My Projects/App/include",
                "C:/My Projects/App/other dir",
                "one",
                "two",
                "C:/My Projects/App",
                "a b"
            ]
        );
        s.set("DEFS", "DEBUG=1 NAME=\\\"x\\\"");
        assert_eq!(s.list("DEFS"), ["DEBUG=1", "NAME=\"x\""]);
    }

    #[test]
    fn reads_xcconfig_files() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        write("Base.xcconfig", "A = base // comment\nB = 1;\n");
        write(
            "App.xcconfig",
            "#include \"Base.xcconfig\"\n#include? \"Missing.xcconfig\"\n\nA = $(inherited) app\nC[sdk=iphoneos*,arch=arm64] = yes\nC[config=Release] = no\n",
        );
        let mut s = settings();
        s.assign_xcconfig(&dir.path().join("App.xcconfig")).unwrap();
        assert_eq!(s.string("A"), "base app");
        assert_eq!(s.string("B"), "1");
        assert_eq!(s.string("C"), "yes");
        assert_eq!(s.assigned().collect::<Vec<_>>(), ["A", "B", "C"]);

        write("Loop.xcconfig", "#include \"Loop.xcconfig\"\n");
        let error = settings()
            .assign_xcconfig(&dir.path().join("Loop.xcconfig"))
            .unwrap_err();
        assert!(format!("{error:#}").contains("includes itself"));
        write("Bad.xcconfig", "A = 1\nnonsense\n");
        let error = settings()
            .assign_xcconfig(&dir.path().join("Bad.xcconfig"))
            .unwrap_err();
        assert!(error.to_string().contains("Bad.xcconfig:2"));
    }
}
