//! `compote new`: a Swift package ready to build with `compote dev`, as the Swift
//! implementation's `NewCommand` makes it (swift/Sources/XToolSupport/NewCommand.swift).

pub mod templates;

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Result, bail};

pub use templates::Template;

/// Where the organization ID is remembered: `<config>/data/CompoteOrgID`, the key the Swift
/// implementation's `DirectoryStorage` uses, so that both read the same one.
const ORG_ID_STORAGE_KEY: &str = "CompoteOrgID";

pub struct Options {
    pub name: Option<String>,
    pub template: Template,
    pub bundle_id: Option<String>,
    pub org_id: Option<String>,
    pub git: bool,
    pub skip_setup: bool,
}

pub fn run(options: &Options) -> Result<()> {
    if !options.skip_setup {
        // perform any remaining setup steps first
        crate::setup::run(true, false)?;
    }

    let name = match &options.name {
        Some(name) => name.clone(),
        None => crate::prompt("Project name: ")?,
    };
    validate_name(&name)?;

    let base = PathBuf::from(&name);
    if base.symlink_metadata().is_ok() {
        bail!("Cannot create {name}: a file already exists at that path.");
    }

    let module = module_name(&name);
    let config = crate::paths::config_directory()?;
    let bundle_id = resolve_bundle_id(options, &module, &config)?;

    println!(
        "Creating {name} from the '{}' template (bundle ID {bundle_id})",
        options.template.name()
    );
    let context = templates::Context {
        name: &name,
        module: &module,
        bundle_id: &bundle_id,
    };
    write_files(
        &base,
        &templates::files(options.template, &context),
        |path| println!("  {path}"),
    )?;

    if options.git {
        if initialize_git(&base) {
            println!("  git repository initialized");
        } else {
            println!(
                "  skipped `git init`: git is missing or the folder is already in a repository"
            );
        }
    }

    println!(
        "
Created {name}. Next steps:
  cd {name}
  compote dev      # build and install on your iPhone
  compote logs     # stream the app's logs"
    );
    Ok(())
}

/// Writes each file under `base` with a final newline, as the Swift implementation does.
pub fn write_files(
    base: &Path,
    files: &[(String, String)],
    mut written: impl FnMut(&str),
) -> Result<()> {
    for (path, contents) in files {
        let file = base.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&file, format!("{contents}\n"))?;
        written(path);
    }
    Ok(())
}

// MARK: - Naming

pub fn validate_name(name: &str) -> Result<()> {
    let first_ok = |c: char| c == '_' || c.is_ascii_alphabetic();
    let other_ok = |c: char| first_ok(c) || c.is_ascii_digit() || c == '-';
    let Some(first) = name.chars().next() else {
        bail!("The project name cannot be empty.");
    };
    if !first_ok(first) {
        bail!(
            "Project name '{name}' is invalid. It must start with one of [a-z, A-Z, _]. Found '{first}'."
        );
    }
    if let Some(invalid) = name.chars().find(|&c| !other_ok(c)) {
        bail!(
            "Project name '{name}' is invalid. It may only contain [a-z, A-Z, 0-9, _, -]. Found '{invalid}'."
        );
    }
    Ok(())
}

pub fn module_name(name: &str) -> String {
    name.replace('-', "_")
}

/// Reverse-DNS identifier: at least two dot-separated parts of ASCII letters, digits and '-'.
pub fn is_valid_reverse_dns(identifier: &str) -> bool {
    let parts: Vec<&str> = identifier.split('.').collect();
    parts.len() >= 2
        && parts.iter().all(|part| {
            !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

// MARK: - Bundle ID

fn org_id_path(config: &Path) -> PathBuf {
    config.join("data").join(ORG_ID_STORAGE_KEY)
}

pub fn saved_org_id(config: &Path) -> Option<String> {
    std::fs::read_to_string(org_id_path(config))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn resolve_bundle_id(options: &Options, module: &str, config: &Path) -> Result<String> {
    if let Some(bundle_id) = &options.bundle_id {
        if !is_valid_reverse_dns(bundle_id) {
            bail!(
                "Bundle ID '{bundle_id}' is invalid. Use reverse-DNS form, e.g. com.yourname.App."
            );
        }
        return Ok(bundle_id.clone());
    }

    let org_id = if let Some(given) = &options.org_id {
        given.clone()
    } else if let Some(saved) = saved_org_id(config) {
        saved
    } else if std::io::stdin().is_terminal() {
        println!(
            "compote needs an organization ID to build bundle IDs, in reverse-DNS form \
             (for example com.yourname). It is remembered for your next projects."
        );
        let id = crate::prompt("Organization ID: ")?;
        if id.is_empty() {
            bail!("The organization ID cannot be empty.");
        }
        id
    } else {
        bail!("Pass --org-id com.yourname or --bundle-id com.yourname.App.");
    };

    if !is_valid_reverse_dns(&org_id) {
        bail!("Organization ID '{org_id}' is invalid. Use reverse-DNS form, e.g. com.yourname.");
    }
    if org_id.to_lowercase().starts_with("com.example") {
        eprintln!("warning: Apple may reject com.example bundle IDs when registering your app.");
    }
    // Swift writes the bare string, without a newline; so does this.
    let _ = crate::paths::write_private(&org_id_path(config), org_id.as_bytes());

    Ok(bundle_id_for(&org_id, module))
}

pub fn bundle_id_for(org_id: &str, module: &str) -> String {
    format!("{org_id}.{}", module.replace('_', "-"))
}

// MARK: - Git

/// Runs `git init` unless git is missing or the directory is already inside a work tree.
///
/// compote needs nothing installed beside it (ADR-4d50): git is used only when it is there,
/// and its absence is reported, not an error, exactly as the Swift implementation does.
fn initialize_git(directory: &Path) -> bool {
    let git = |arguments: &[&str]| -> Option<bool> {
        Command::new("git")
            .args(arguments)
            .current_dir(directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()
            .map(|status| status.success())
    };
    if git(&["rev-parse", "--is-inside-work-tree"]) == Some(true) {
        return false;
    }
    git(&["init", "--quiet"]) == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::config::Config;

    #[test]
    fn accepts_valid_names() {
        for name in ["Hello", "my-app", "_Private", "App2"] {
            validate_name(name).unwrap();
        }
    }

    #[test]
    fn rejects_invalid_names() {
        for name in ["", "2App", "my app", "café", "a.b"] {
            assert!(validate_name(name).is_err(), "{name}");
        }
        assert_eq!(
            validate_name("2App").unwrap_err().to_string(),
            "Project name '2App' is invalid. It must start with one of [a-z, A-Z, _]. Found '2'."
        );
        assert_eq!(
            validate_name("my app").unwrap_err().to_string(),
            "Project name 'my app' is invalid. It may only contain [a-z, A-Z, 0-9, _, -]. Found ' '."
        );
    }

    #[test]
    fn derives_module_name_and_bundle_id() {
        assert_eq!(module_name("my-app"), "my_app");
        assert_eq!(bundle_id_for("com.you", "my_app"), "com.you.my-app");
    }

    #[test]
    fn validates_reverse_dns() {
        assert!(is_valid_reverse_dns("com.yourname"));
        assert!(is_valid_reverse_dns("dev.you.My-App2"));
        assert!(!is_valid_reverse_dns("yourname"));
        assert!(!is_valid_reverse_dns("com..you"));
        assert!(!is_valid_reverse_dns("com.you_name"));
        assert!(!is_valid_reverse_dns("com.café"));
    }

    #[test]
    fn templates_produce_valid_config() {
        let context = templates::Context {
            name: "my-app",
            module: "my_app",
            bundle_id: "com.you.my-app",
        };
        for template in Template::ALL {
            let files = templates::files(template, &context);
            let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
            let mut unique = paths.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), paths.len(), "duplicate paths");
            for required in [
                "Package.swift",
                "compote.yml",
                ".gitignore",
                "README.md",
                "Sources/my_app/my_appApp.swift",
            ] {
                assert!(paths.contains(&required), "{required} in {template:?}");
            }
            for (path, contents) in &files {
                for placeholder in [
                    "@NAME@",
                    "@MODULE@",
                    "@BUNDLE_ID@",
                    "@WIDGET_",
                    "@EXTENSIONS@",
                ] {
                    assert!(
                        !contents.contains(placeholder),
                        "{placeholder} left in {path}"
                    );
                }
            }
            let yml = &files.iter().find(|(p, _)| p == "compote.yml").unwrap().1;
            let config = Config::parse(yml).unwrap();
            assert_eq!(config.bundle_id.as_deref(), Some("com.you.my-app"));
            assert_eq!(config.product.as_deref(), Some("my_app"));
            assert_eq!(
                config.extensions.as_ref().map_or(0, Vec::len),
                usize::from(template == Template::Widget)
            );
        }
    }

    #[test]
    fn widget_template_declares_extension_point() {
        let context = templates::Context {
            name: "Hello",
            module: "Hello",
            bundle_id: "com.you.Hello",
        };
        let files = templates::files(Template::Widget, &context);
        let plist = &files
            .iter()
            .find(|(p, _)| p == "HelloWidget-Info.plist")
            .unwrap()
            .1;
        let parsed = plist::Value::from_reader_xml(plist.as_bytes()).unwrap();
        let point = parsed
            .as_dictionary()
            .and_then(|d| d.get("NSExtension"))
            .and_then(|e| e.as_dictionary())
            .and_then(|e| e.get("NSExtensionPointIdentifier"))
            .and_then(|p| p.as_string());
        assert_eq!(point, Some("com.apple.widgetkit-extension"));
    }

    /// The manifest and the config of the widget template, compared line for line with what
    /// the Swift string literals of ProjectTemplate.swift produce.
    #[test]
    fn widget_manifest_and_config_match_swift() {
        let context = templates::Context {
            name: "my-app",
            module: "my_app",
            bundle_id: "com.you.my-app",
        };
        let files = templates::files(Template::Widget, &context);
        let get = |name: &str| files.iter().find(|(p, _)| p == name).unwrap().1.clone();
        assert!(get("Package.swift").contains(
            "        .library(name: \"my_app\", targets: [\"my_app\"]),\n        .library(name: \"my_appWidget\", targets: [\"my_appWidget\"]),\n    ],"
        ));
        assert!(get("Package.swift").contains(
            "        .target(name: \"my_app\"),\n        .target(name: \"my_appWidget\"),\n    ]\n)"
        ));
        assert!(get("compote.yml").starts_with(
            "version: 1\nbundleID: com.you.my-app\nproduct: my_app\ndisplayName: my-app\nextensions:\n  - product: my_appWidget\n    infoPath: my_appWidget-Info.plist\n\n# Variants"
        ));
        assert!(get("README.md").ends_with("then\nsearch for my-app."));
    }

    #[test]
    fn writes_files_with_a_final_newline() {
        let dir = tempfile::tempdir().unwrap();
        let mut seen = Vec::new();
        write_files(dir.path(), &[("a/b.txt".into(), "x".into())], |p| {
            seen.push(p.to_owned())
        })
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a/b.txt")).unwrap(),
            "x\n"
        );
        assert_eq!(seen, ["a/b.txt"]);
    }
}
