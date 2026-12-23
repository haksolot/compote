//! Workspaces (`.xcworkspace`) and schemes (`.xcscheme`), both small XML files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use super::project::normalize;

#[derive(Debug, Default)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Element>,
}

impl Element {
    fn get(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }
}

fn read_xml(path: &Path) -> Result<Element> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Could not read {}", path.display()))?;
    parse_xml(&text).with_context(|| format!("Could not read {}", path.display()))
}

fn parse_xml(text: &str) -> Result<Element> {
    let mut reader = Reader::from_str(text);
    let mut stack = vec![Element::default()];
    let element = |start: &BytesStart| -> Result<Element> {
        let mut attributes = Vec::new();
        for attribute in start.attributes() {
            let attribute = attribute?;
            attributes.push((
                attribute.key.as_ref().to_owned(),
                quick_xml::escape::unescape(&attribute.value)?.into_owned(),
            ));
        }
        Ok(Element {
            name: start.name().as_ref().to_owned(),
            attributes,
            children: Vec::new(),
        })
    };
    loop {
        match reader.read_event()? {
            Event::Start(start) => stack.push(element(&start)?),
            Event::Empty(start) => {
                let element = element(&start)?;
                stack
                    .last_mut()
                    .context("unbalanced")?
                    .children
                    .push(element);
            }
            Event::End(_) => {
                let done = stack.pop().context("unbalanced")?;
                stack.last_mut().context("unbalanced")?.children.push(done);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        bail!("an element has no end");
    }
    let mut document = stack.pop().unwrap_or_default();
    document.children.pop().context("empty")
}

/// The projects a workspace lists, in its order.
pub fn workspace_projects(workspace: &Path) -> Result<Vec<PathBuf>> {
    let root = read_xml(&workspace.join("contents.xcworkspacedata"))?;
    let base = workspace.parent().unwrap_or(Path::new(".")).to_owned();
    let mut out = Vec::new();
    collect(&root, &base, &base, &mut out)?;
    Ok(out)
}

fn collect(
    element: &Element,
    container: &Path,
    group: &Path,
    out: &mut Vec<PathBuf>,
) -> Result<()> {
    for child in &element.children {
        let location = child.get("location").unwrap_or("group:");
        let (kind, path) = location.split_once(':').unwrap_or(("group", location));
        let place = match kind {
            "group" => group.join(path),
            "container" => container.join(path),
            "absolute" => PathBuf::from(path),
            "self" => continue,
            other => bail!("unknown location '{other}:{path}' in the workspace"),
        };
        let place = normalize(&place);
        match child.name.as_str() {
            "Group" => collect(child, container, &place, out)?,
            // Other files are only there to be seen in Xcode.
            "FileRef" if place.extension().is_some_and(|e| e == "xcodeproj") => out.push(place),
            _ => {}
        }
    }
    Ok(())
}

/// A target a scheme names.
#[derive(Debug, Clone, PartialEq)]
pub struct Reference {
    pub project: PathBuf,
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scheme {
    pub name: String,
    /// The targets it builds to run.
    pub targets: Vec<Reference>,
    /// The target it launches.
    pub runnable: Option<Reference>,
}

fn directories(container: &Path) -> Vec<PathBuf> {
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME"));
    let mut out = vec![container.join("xcshareddata/xcschemes")];
    if let Ok(user) = user {
        out.push(container.join(format!("xcuserdata/{user}.xcuserdatad/xcschemes")));
    }
    out
}

/// The names of the schemes in the containers, sorted.
pub fn names(containers: &[PathBuf]) -> Vec<String> {
    let mut out: Vec<String> = containers
        .iter()
        .flat_map(|c| directories(c))
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            name.strip_suffix(".xcscheme").map(str::to_owned)
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Finds a scheme in the workspace or project, or in the projects of the workspace.
pub fn find(name: &str, containers: &[PathBuf]) -> Result<Scheme> {
    if name.is_empty() || name.contains(['/', '\\']) {
        bail!("Invalid Xcode scheme name: '{name}'.");
    }
    let mut found: Vec<(PathBuf, &PathBuf)> = Vec::new();
    for container in containers {
        for directory in directories(container) {
            let path = directory.join(format!("{name}.xcscheme"));
            if path.is_file() && !found.iter().any(|(p, _)| *p == path) {
                found.push((path, container));
            }
        }
    }
    match found.as_slice() {
        [(path, container)] => read(name, path, container),
        [] => {
            let known = names(containers);
            if known.is_empty() {
                bail!(
                    "Could not find Xcode scheme '{name}': the project shares no scheme. Build it without --scheme, or share the scheme in Xcode (Product > Scheme > Manage Schemes)."
                );
            }
            bail!(
                "Could not find Xcode scheme '{name}'. The project has: {}.",
                known.join(", ")
            )
        }
        several => {
            let paths: Vec<_> = several
                .iter()
                .map(|(p, _)| p.display().to_string())
                .collect();
            bail!("Ambiguous Xcode scheme '{name}': {}.", paths.join(", "))
        }
    }
}

fn read(name: &str, path: &Path, container: &Path) -> Result<Scheme> {
    let root = read_xml(path)?;
    // References of a project's own workspace are relative to the project's directory.
    let mut base = container.parent().unwrap_or(Path::new("."));
    if base.extension().is_some_and(|e| e == "xcodeproj") {
        base = base.parent().unwrap_or(Path::new("."));
    }
    let reference = |element: &Element| -> Result<Reference> {
        let target = element
            .child("BuildableReference")
            .with_context(|| format!("Scheme '{name}' names no target"))?;
        let container = target.get("ReferencedContainer").unwrap_or_default();
        let Some(path) = container
            .strip_prefix("container:")
            .filter(|p| !p.is_empty())
        else {
            bail!("Unsupported scheme container: '{container}'.");
        };
        Ok(Reference {
            project: normalize(&base.join(path)),
            id: target
                .get("BlueprintIdentifier")
                .unwrap_or_default()
                .to_owned(),
            name: target.get("BlueprintName").unwrap_or_default().to_owned(),
        })
    };
    let targets = root
        .child("BuildAction")
        .and_then(|b| b.child("BuildActionEntries"))
        .map(|b| b.children.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|e| e.get("buildForRunning") != Some("NO"))
        .map(reference)
        .collect::<Result<_>>()?;
    let launch = root.child("LaunchAction");
    let runnable = match launch.and_then(|l| l.child("BuildableProductRunnable")) {
        Some(runnable) => Some(reference(runnable)?),
        None if launch.is_some_and(|l| {
            l.child("PathRunnable").is_some() || l.child("RemoteRunnable").is_some()
        }) =>
        {
            bail!("Scheme '{name}' does not launch a target product.")
        }
        None => None,
    };
    Ok(Scheme {
        name: name.to_owned(),
        targets,
        runnable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEME: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Scheme version="1.3">
  <BuildAction>
    <BuildActionEntries>
      <BuildActionEntry buildForRunning="YES">
        <BuildableReference BlueprintIdentifier="T1" BuildableName="A &amp; B.app" BlueprintName="A &amp; B" ReferencedContainer="container:Sub/App.xcodeproj"/>
      </BuildActionEntry>
      <BuildActionEntry buildForRunning="NO">
        <BuildableReference BlueprintIdentifier="T2" BlueprintName="Tests" ReferencedContainer="container:Sub/App.xcodeproj"/>
      </BuildActionEntry>
    </BuildActionEntries>
  </BuildAction>
  <LaunchAction buildConfiguration="Debug">
    <BuildableProductRunnable>
      <BuildableReference BlueprintIdentifier="T1" BlueprintName="A &amp; B" ReferencedContainer="container:Sub/App.xcodeproj"/>
    </BuildableProductRunnable>
  </LaunchAction>
</Scheme>"#;

    #[test]
    fn reads_workspaces_and_schemes() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("All.xcworkspace");
        let schemes = workspace.join("xcshareddata/xcschemes");
        std::fs::create_dir_all(&schemes).unwrap();
        std::fs::write(
            workspace.join("contents.xcworkspacedata"),
            r#"<?xml version="1.0"?><Workspace version="1.0"><FileRef location="group:README.md"></FileRef><Group location="container:Sub" name="Sub"><FileRef location="group:App.xcodeproj"/></Group><FileRef location="group:Pods/Pods.xcodeproj"/></Workspace>"#,
        )
        .unwrap();
        let sub = dir.path().join("Sub/App.xcodeproj");
        assert_eq!(
            workspace_projects(&workspace).unwrap(),
            [sub.clone(), dir.path().join("Pods/Pods.xcodeproj")]
        );

        std::fs::write(schemes.join("Main.xcscheme"), SCHEME).unwrap();
        let containers = [workspace, sub.clone()];
        let scheme = find("Main", &containers).unwrap();
        let app = Reference {
            project: sub,
            id: "T1".into(),
            name: "A & B".into(),
        };
        assert_eq!(scheme.targets, vec![app.clone()]);
        assert_eq!(scheme.runnable, Some(app));
        let error = find("Other", &containers).unwrap_err().to_string();
        assert!(error.contains("The project has: Main."), "{error}");
        assert!(find("../x", &containers).is_err());
    }

    #[test]
    fn refuses_broken_xml() {
        assert!(parse_xml("<a><b></a>").is_err());
        assert!(parse_xml("").is_err());
    }
}
