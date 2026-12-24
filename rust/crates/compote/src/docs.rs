//! Every `compote` command and option that README.md and docs/ show exists.

use std::path::Path;

use clap::{ArgAction, CommandFactory};

use crate::Cli;

/// Options in the docs that are those of other programs: compote-mirror's.
const OF_OTHER_PROGRAMS: [&str; 1] = ["--wifi"];

/// The command lines and the options of a Markdown page: in its code blocks, the lines that
/// start with `compote`, after a `$` where the output is shown too; elsewhere, what is in `code`.
fn code(page: &str) -> (Vec<String>, Vec<String>) {
    let (mut commands, mut options) = (Vec::new(), Vec::new());
    // The language of the code block we are in.
    let mut block: Option<&str> = None;
    let mut text = String::new();
    for line in page.lines() {
        if let Some(language) = line.trim_start().strip_prefix("```") {
            block = block.is_none().then_some(language);
        } else if let Some(language) = block {
            let typed = line.trim().strip_prefix("$ ");
            let Some(line) =
                typed.or((!language.is_empty() && language != "console").then_some(line))
            else {
                continue;
            };
            let line = line.split(" #").next().unwrap_or(line);
            commands.extend(
                line.split("&&")
                    .flat_map(|part| part.split(" | "))
                    .map(|part| part.trim().to_owned())
                    .filter(|part| part.starts_with("compote ")),
            );
        } else {
            text.push_str(line.trim());
            text.push(' ');
        }
        // Code spans end with their paragraph.
        if line.trim().is_empty() {
            text.push_str("\n\n");
        }
    }
    for paragraph in text.split("\n\n") {
        for span in paragraph.replace("\\|", "/").split('`').skip(1).step_by(2) {
            if span.starts_with("compote ") {
                commands.push(span.to_owned());
            } else if span.starts_with('-') {
                options.push(span.to_owned());
            }
        }
    }
    (commands, options)
}

/// What is wrong with a command line, if anything.
fn wrong(line: &str) -> Option<String> {
    let mut command = Cli::command();
    command.build();
    let mut words = line.split_whitespace().skip(1).peekable();
    if words.next_if_eq(&"help").is_some() && words.peek() == Some(&"<command>") {
        return None;
    }
    while let Some(word) = words.next() {
        let word = word.trim_start_matches('[').trim_end_matches([']', ',']);
        if word == "--" {
            break;
        }
        if word.starts_with('-') && word != "-" {
            let name = word.split('=').next().unwrap_or(word);
            let argument = command.get_arguments().find(|a| is_named(a, name));
            let Some(argument) = argument else {
                return Some(format!("`{line}`: no {name}"));
            };
            let takes_value = matches!(argument.get_action(), ArgAction::Set | ArgAction::Append);
            if takes_value && !word.contains('=') {
                words.next();
            }
        } else if let Some(sub) = command.find_subcommand(word) {
            command = sub.clone();
        } else if command.get_positionals().next().is_none() {
            return Some(format!("`{line}`: no {word}"));
        }
    }
    command
        .is_hide_set()
        .then(|| format!("`{line}`: a hidden command"))
}

fn is_named(argument: &clap::Arg, name: &str) -> bool {
    if let Some(long) = name.strip_prefix("--") {
        return argument.get_long() == Some(long)
            || argument
                .get_all_aliases()
                .is_some_and(|a| a.contains(&long));
    }
    argument.get_short().map(|c| format!("-{c}")).as_deref() == Some(name)
}

fn has_option(command: &clap::Command, name: &str) -> bool {
    command.get_arguments().any(|a| is_named(a, name))
        || command.get_subcommands().any(|c| has_option(c, name))
}

#[test]
fn the_docs_show_only_commands_that_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut pages = vec![root.join("README.md"), root.join("rust/README.md")];
    let docs = std::fs::read_dir(root.join("docs")).unwrap();
    pages.extend(docs.map(|entry| entry.unwrap().path()));
    let mut cli = Cli::command();
    cli.build();
    let (mut seen, mut errors) = (0, Vec::new());
    for path in pages
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
    {
        let page = std::fs::read_to_string(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        let (commands, options) = code(&page);
        seen += commands.len();
        errors.extend(
            commands
                .iter()
                .filter_map(|line| Some(format!("{name}: {}", wrong(line)?))),
        );
        for option in options {
            // `-c, --configuration debug/release`, `--usb`
            for word in option
                .split([' ', ',', '='])
                .filter(|w| w.starts_with("--"))
            {
                if word != "--" && !has_option(&cli, word) && !OF_OTHER_PROGRAMS.contains(&word) {
                    errors.push(format!("{name}: no option {word}"));
                }
            }
        }
    }
    assert!(
        seen > 100,
        "only {seen} commands found: is the reading right?"
    );
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn a_wrong_command_is_seen() {
    for line in [
        "compote stop",
        "compote sdk erase now",
        "compote ds devices add",
        "compote dev --host",
        "compote logs --colour red",
        "compote dev build-server",
    ] {
        let expected = line != "compote dev --host" && line != "compote sdk erase now";
        assert_eq!(wrong(line).is_some(), expected, "{line}");
    }
    let (commands, options) = code(
        "Run `compote dev --watch` or `--usb`.\n\n```bash\n$ compote new A && cd A   # x\ncompote logs | head\n```\n",
    );
    assert_eq!(
        commands,
        ["compote new A", "compote logs", "compote dev --watch"]
    );
    assert_eq!(options, ["--usb"]);
}
