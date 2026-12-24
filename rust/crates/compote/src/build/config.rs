//! compote.yml: the project configuration, and its environments.
//!
//! Mirrors `PackSchema` in the Swift implementation (swift/Sources/XToolSupport/PackSchema.swift):
//! same keys, same validation messages, same environment resolution.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use plist::Value;
use serde::Deserialize;

/// Info.plist key holding the selected environment's name and values.
pub const ENVIRONMENT_INFO_KEY: &str = "CompoteEnvironment";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub version: u32,
    #[serde(rename = "orgID")]
    pub org_id: Option<String>,
    #[serde(rename = "bundleID")]
    pub bundle_id: Option<String>,
    pub product: Option<String>,
    /// Path to Package.swift, an Xcode workspace, or an Xcode project, relative to compote.yml.
    pub project: Option<String>,
    pub scheme: Option<String>,
    pub info_path: Option<String>,
    pub entitlements_path: Option<String>,
    pub icon_path: Option<String>,
    pub resources: Option<Vec<String>>,
    pub extensions: Option<Vec<Extension>>,
    pub watch: Option<Watch>,
    /// Read by the LSP configuration, not ported yet.
    #[allow(dead_code)]
    pub skip_lsp: Option<bool>,
    /// Name shown under the app icon (`CFBundleDisplayName`).
    pub display_name: Option<String>,
    /// Extra Info.plist keys for the app. Take precedence over the file at `infoPath`.
    pub info: Option<BTreeMap<String, InfoValue>>,
    pub environments: Option<BTreeMap<String, Environment>>,
    pub default_environment: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    #[serde(rename = "bundleID")]
    pub bundle_id: Option<String>,
    #[serde(rename = "bundleIDSuffix")]
    pub bundle_id_suffix: Option<String>,
    pub display_name: Option<String>,
    pub icon_path: Option<String>,
    pub info_path: Option<String>,
    pub entitlements_path: Option<String>,
    pub info: Option<BTreeMap<String, InfoValue>>,
    pub values: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    pub product: String,
    #[serde(rename = "bundleID")]
    pub bundle_id: Option<String>,
    pub info_path: String,
    pub resources: Option<Vec<String>>,
    pub entitlements_path: Option<String>,
}

/// The Apple Watch app that the iOS app carries (SPEC-70e5).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Watch {
    pub product: String,
    pub info_path: Option<String>,
    #[serde(rename = "bundleID")]
    pub bundle_id: Option<String>,
    pub display_name: Option<String>,
    pub icon_path: Option<String>,
    pub resources: Option<Vec<String>>,
    pub entitlements_path: Option<String>,
    /// Minimum watchOS version.
    pub deployment_target: Option<String>,
    /// The iOS app is a generated container that never launches.
    #[serde(default)]
    pub watch_only: bool,
}

/// A property list value written in YAML: string, boolean, number, list or dictionary.
#[derive(Debug, Clone, PartialEq)]
pub struct InfoValue(pub Value);

impl<'de> Deserialize<'de> for InfoValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let yaml = serde_yaml::Value::deserialize(d)?;
        yaml_to_plist(&yaml)
            .map(InfoValue)
            .map_err(serde::de::Error::custom)
    }
}

fn yaml_to_plist(value: &serde_yaml::Value) -> std::result::Result<Value, String> {
    use serde_yaml::Value as Y;
    const EXPECTED: &str = "Expected a string, boolean, number, list or dictionary.";
    Ok(match value {
        Y::Bool(b) => Value::Boolean(*b),
        Y::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Integer(i.into())
            } else if let Some(u) = n.as_u64() {
                Value::Integer(u.into())
            } else {
                Value::Real(n.as_f64().ok_or(EXPECTED)?)
            }
        }
        Y::String(s) => Value::String(s.clone()),
        Y::Sequence(items) => Value::Array(
            items
                .iter()
                .map(yaml_to_plist)
                .collect::<std::result::Result<_, _>>()?,
        ),
        Y::Mapping(map) => {
            let mut dict = plist::Dictionary::new();
            for (k, v) in map {
                let key = match k {
                    Y::String(s) => s.clone(),
                    Y::Bool(b) => b.to_string(),
                    Y::Number(n) => n.to_string(),
                    _ => return Err(EXPECTED.into()),
                };
                dict.insert(key, yaml_to_plist(v)?);
            }
            Value::Dictionary(dict)
        }
        Y::Tagged(tagged) => yaml_to_plist(&tagged.value)?,
        Y::Null => return Err(EXPECTED.into()),
    })
}

/// How the app's bundle ID is formed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdSpecifier {
    OrgId(String),
    BundleId(String),
}

impl IdSpecifier {
    pub fn form_bundle_id(&self, product: &str) -> String {
        match self {
            IdSpecifier::OrgId(org) => format!("{org}.{product}"),
            IdSpecifier::BundleId(id) => id.clone(),
        }
    }
}

fn has_png_extension(path: &str) -> bool {
    Path::new(path).extension().and_then(|e| e.to_str()) == Some("png")
}

impl Watch {
    fn validate(&self) -> Result<()> {
        if self.product.is_empty() {
            bail!("compote.yml: watch.product is empty.");
        }
        if self.icon_path.is_some() {
            bail!(
                "compote.yml: watch.iconPath is not supported yet: compote only makes the icons of iOS apps. Remove it to build the watch app without an icon."
            );
        }
        if let Some(target) = &self.deployment_target {
            let numbers: Vec<&str> = target.split('.').collect();
            let is_number =
                |n: &&str| (1..=3).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit());
            if numbers.len() > 3 || !numbers.iter().all(is_number) {
                bail!(
                    "compote.yml: watch.deploymentTarget should be a watchOS version such as '10.0'. Got '{target}'."
                );
            }
        }
        Ok(())
    }
}

impl Config {
    pub fn parse(yaml: &str) -> Result<Self> {
        let config: Config = serde_yaml::from_str(yaml).context("compote.yml")?;
        config.validate()?;
        Ok(config)
    }

    /// The configuration written when a SwiftPM project has none.
    pub const DEFAULT_YAML: &'static str = "version: 1\norgID: com.example\n";

    pub fn validate(&self) -> Result<()> {
        if self.version != 1 {
            bail!("compote.yml: Unsupported schema version: {}", self.version);
        }
        if let Some(icon) = &self.icon_path
            && !has_png_extension(icon)
        {
            let ext = Path::new(icon)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            bail!("compote.yml: iconPath should have a 'png' path extension. Got '{ext}'.");
        }
        for (name, env) in self.environments.iter().flatten() {
            if let Some(icon) = &env.icon_path
                && !has_png_extension(icon)
            {
                bail!(
                    "compote.yml: environments.{name}.iconPath should have a 'png' path extension."
                );
            }
            if env.bundle_id_suffix.is_some() && env.bundle_id.is_none() && self.bundle_id.is_none()
            {
                bail!(
                    "compote.yml: environments.{name}.bundleIDSuffix requires a top-level bundleID."
                );
            }
        }
        if let Some(watch) = &self.watch {
            watch.validate()?;
        }
        if let Some(default) = &self.default_environment
            && !self
                .environments
                .as_ref()
                .is_some_and(|e| e.contains_key(default))
        {
            bail!("compote.yml: defaultEnvironment '{default}' is not one of the environments.");
        }
        if let Some(project) = &self.project {
            let path = Path::new(project);
            let is_manifest = path.file_name().and_then(|n| n.to_str()) == Some("Package.swift");
            let is_xcode = matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("xcworkspace" | "xcodeproj")
            );
            if !is_manifest && !is_xcode {
                bail!(
                    "compote.yml: project must point to Package.swift, an .xcworkspace, or an .xcodeproj."
                );
            }
        }
        Ok(())
    }

    pub fn id_specifier(&self) -> Option<IdSpecifier> {
        match (&self.bundle_id, &self.org_id) {
            (Some(id), _) => Some(IdSpecifier::BundleId(id.clone())),
            (None, Some(org)) => Some(IdSpecifier::OrgId(org.clone())),
            (None, None) => None,
        }
    }

    /// The configuration with the named environment applied: `name` if given, else
    /// `defaultEnvironment`. Returns the configuration unchanged when no environment applies.
    pub fn resolving_environment(&self, name: Option<&str>) -> Result<(Config, Option<String>)> {
        let Some(selected) = name.or(self.default_environment.as_deref()) else {
            return Ok((self.clone(), None));
        };
        let empty = BTreeMap::new();
        let environments = self.environments.as_ref().unwrap_or(&empty);
        let Some(env) = environments.get(selected) else {
            if environments.is_empty() {
                bail!("compote.yml defines no environments, so --env {selected} can't be used.");
            }
            let known: Vec<&str> = environments.keys().map(String::as_str).collect();
            bail!(
                "Unknown environment '{selected}'. compote.yml defines: {}.",
                known.join(", ")
            );
        };

        let mut resolved = self.clone();
        if let Some(id) = &env.bundle_id {
            resolved.bundle_id = Some(id.clone());
        } else if let (Some(suffix), Some(id)) = (&env.bundle_id_suffix, &self.bundle_id) {
            resolved.bundle_id = Some(format!("{id}{suffix}"));
            // The suffix goes to the app's part of the watch app's ID, which must start with
            // the app's: com.example.app.watch becomes com.example.app.dev.watch.
            if let Some(watch) = &mut resolved.watch
                && let Some(own) = watch
                    .bundle_id
                    .as_deref()
                    .and_then(|w| w.strip_prefix(id.as_str())?.strip_prefix('.'))
            {
                watch.bundle_id = Some(format!("{id}{suffix}.{own}"));
            }
        }
        resolved.display_name = env
            .display_name
            .clone()
            .or_else(|| self.display_name.clone());
        resolved.icon_path = env.icon_path.clone().or_else(|| self.icon_path.clone());
        resolved.info_path = env.info_path.clone().or_else(|| self.info_path.clone());
        resolved.entitlements_path = env
            .entitlements_path
            .clone()
            .or_else(|| self.entitlements_path.clone());

        let mut info = self.info.clone().unwrap_or_default();
        info.extend(env.info.clone().unwrap_or_default());
        let mut values = plist::Dictionary::new();
        for (k, v) in env.values.iter().flatten() {
            values.insert(k.clone(), Value::String(v.clone()));
        }
        let mut environment = plist::Dictionary::new();
        environment.insert("Name".into(), Value::String(selected.to_owned()));
        environment.insert("Values".into(), Value::Dictionary(values));
        info.insert(
            ENVIRONMENT_INFO_KEY.into(),
            InfoValue(Value::Dictionary(environment)),
        );
        resolved.info = Some(info);

        resolved.validate()?;
        Ok((resolved, Some(selected.to_owned())))
    }

    /// Info.plist entries from compote.yml (`info`, `displayName`).
    pub fn extra_info(&self) -> plist::Dictionary {
        let mut dict = plist::Dictionary::new();
        for (k, v) in self.info.iter().flatten() {
            dict.insert(k.clone(), v.0.clone());
        }
        if let Some(name) = &self.display_name {
            dict.insert("CFBundleDisplayName".into(), Value::String(name.clone()));
        }
        dict
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABS: &str = r#"
version: 1
bundleID: com.example.demotabs
product: DemoTabs
displayName: DemoTabs
info:
  ITSAppUsesNonExemptEncryption: false
  LSApplicationQueriesSchemes: [https, mailto]
  Ratio: 1.5
  Count: 3
environments:
  dev:
    bundleIDSuffix: .dev
    displayName: DemoTabs Dev
    info:
      UIStatusBarHidden: true
    values:
      API_URL: https://dev.example.com
  prod:
    values:
      API_URL: https://api.example.com
defaultEnvironment: dev
"#;

    #[test]
    fn parses_info_values_as_plist() {
        let config = Config::parse(TABS).unwrap();
        let info = config.extra_info();
        assert_eq!(info["ITSAppUsesNonExemptEncryption"], Value::Boolean(false));
        assert_eq!(info["Ratio"], Value::Real(1.5));
        assert_eq!(info["Count"], Value::Integer(3.into()));
        assert_eq!(
            info["LSApplicationQueriesSchemes"],
            Value::Array(vec!["https".into(), "mailto".into()])
        );
        assert_eq!(
            info["CFBundleDisplayName"],
            Value::String("DemoTabs".into())
        );
    }

    #[test]
    fn default_environment_applies() {
        let config = Config::parse(TABS).unwrap();
        let (resolved, env) = config.resolving_environment(None).unwrap();
        assert_eq!(env.as_deref(), Some("dev"));
        assert_eq!(
            resolved.bundle_id.as_deref(),
            Some("com.example.demotabs.dev")
        );
        assert_eq!(resolved.display_name.as_deref(), Some("DemoTabs Dev"));
        let info = resolved.extra_info();
        assert_eq!(info["UIStatusBarHidden"], Value::Boolean(true));
        assert_eq!(info["ITSAppUsesNonExemptEncryption"], Value::Boolean(false));
        let env = info[ENVIRONMENT_INFO_KEY].as_dictionary().unwrap();
        assert_eq!(env["Name"], Value::String("dev".into()));
        let values = env["Values"].as_dictionary().unwrap();
        assert_eq!(
            values["API_URL"],
            Value::String("https://dev.example.com".into())
        );
    }

    #[test]
    fn explicit_environment_keeps_base_values() {
        let config = Config::parse(TABS).unwrap();
        let (resolved, _) = config.resolving_environment(Some("prod")).unwrap();
        assert_eq!(resolved.bundle_id.as_deref(), Some("com.example.demotabs"));
        assert_eq!(resolved.display_name.as_deref(), Some("DemoTabs"));
        assert!(!resolved.extra_info().contains_key("UIStatusBarHidden"));
    }

    #[test]
    fn unknown_environment_names_the_known_ones() {
        let config = Config::parse(TABS).unwrap();
        let err = config
            .resolving_environment(Some("staging"))
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "Unknown environment 'staging'. compote.yml defines: dev, prod."
        );
        let bare = Config::parse("version: 1\norgID: com.example\n").unwrap();
        let err = bare
            .resolving_environment(Some("dev"))
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "compote.yml defines no environments, so --env dev can't be used."
        );
    }

    #[test]
    fn no_environment_leaves_info_untouched() {
        let config = Config::parse("version: 1\norgID: com.example\n").unwrap();
        let (resolved, env) = config.resolving_environment(None).unwrap();
        assert!(env.is_none());
        assert!(resolved.extra_info().is_empty());
        assert_eq!(
            resolved.id_specifier().unwrap().form_bundle_id("App"),
            "com.example.App"
        );
    }

    #[test]
    fn validation_matches_swift_messages() {
        let err = |yaml: &str| Config::parse(yaml).unwrap_err().to_string();
        assert_eq!(
            err("version: 2\n"),
            "compote.yml: Unsupported schema version: 2"
        );
        assert_eq!(
            err("version: 1\niconPath: icon.jpg\n"),
            "compote.yml: iconPath should have a 'png' path extension. Got 'jpg'."
        );
        assert_eq!(
            err("version: 1\nenvironments:\n  dev:\n    bundleIDSuffix: .dev\n"),
            "compote.yml: environments.dev.bundleIDSuffix requires a top-level bundleID."
        );
        assert_eq!(
            err("version: 1\ndefaultEnvironment: dev\n"),
            "compote.yml: defaultEnvironment 'dev' is not one of the environments."
        );
        assert_eq!(
            err("version: 1\nproject: foo/bar\n"),
            "compote.yml: project must point to Package.swift, an .xcworkspace, or an .xcodeproj."
        );
    }

    const WATCH: &str = "version: 1\nbundleID: com.example.w\nwatch:\n  product: WWatch\n";

    #[test]
    fn watch_parses() {
        let watch = Config::parse(WATCH).unwrap().watch.unwrap();
        assert_eq!(watch.product, "WWatch");
        assert!(!watch.watch_only);
        assert!(watch.bundle_id.is_none() && watch.deployment_target.is_none());

        let yaml = format!(
            "{WATCH}  infoPath: W.plist\n  bundleID: com.example.w.x\n  displayName: W\n  \
             resources: [a]\n  entitlementsPath: W.entitlements\n  deploymentTarget: '10.0'\n  \
             watchOnly: true\n"
        );
        let watch = Config::parse(&yaml).unwrap().watch.unwrap();
        assert_eq!(watch.info_path.as_deref(), Some("W.plist"));
        assert_eq!(watch.bundle_id.as_deref(), Some("com.example.w.x"));
        assert_eq!(watch.display_name.as_deref(), Some("W"));
        assert_eq!(watch.resources.unwrap(), ["a"]);
        assert_eq!(watch.entitlements_path.as_deref(), Some("W.entitlements"));
        assert_eq!(watch.deployment_target.as_deref(), Some("10.0"));
        assert!(watch.watch_only);
        // Without quotes too, although it is a number in YAML.
        let watch = Config::parse(&format!("{WATCH}  deploymentTarget: 10.0\n"));
        let watch = watch.unwrap().watch.unwrap();
        assert_eq!(watch.deployment_target.as_deref(), Some("10.0"));
    }

    #[test]
    fn watch_errors_name_the_key() {
        let base = "version: 1\nbundleID: com.example.w\n";
        for (yaml, key) in [
            (format!("{WATCH}  infoPlist: x\n"), "infoPlist"),
            (format!("{base}watch:\n  infoPath: x\n"), "product"),
            (format!("{base}watch:\n  product: ''\n"), "watch.product"),
            (format!("{WATCH}  iconPath: i.png\n"), "watch.iconPath"),
            (
                format!("{WATCH}  deploymentTarget: ten\n"),
                "watch.deploymentTarget",
            ),
        ] {
            let error = format!("{:#}", Config::parse(&yaml).unwrap_err());
            assert!(error.contains(key), "{yaml}: {error}");
            assert!(error.contains("watch"), "{yaml}: {error}");
        }
    }

    #[test]
    fn the_suffix_of_an_environment_applies_to_the_watch_app() {
        let id = |watch: &str| {
            let yaml = format!(
                "{WATCH}  bundleID: {watch}\nenvironments:\n  dev:\n    bundleIDSuffix: .dev\n"
            );
            let config = Config::parse(&yaml).unwrap();
            let (resolved, _) = config.resolving_environment(Some("dev")).unwrap();
            assert_eq!(resolved.bundle_id.as_deref(), Some("com.example.w.dev"));
            resolved.watch.unwrap().bundle_id.unwrap()
        };
        assert_eq!(id("com.example.w.x"), "com.example.w.dev.x");
        // Not the app's to begin with: refused later, as it is.
        assert_eq!(id("com.example.wx"), "com.example.wx");
    }

    #[test]
    fn extensions_parse() {
        let config = Config::parse(
            "version: 1\nbundleID: com.example.w\nextensions:\n  - product: WWidget\n    infoPath: WWidget-Info.plist\n",
        )
        .unwrap();
        let ext = &config.extensions.unwrap()[0];
        assert_eq!(ext.product, "WWidget");
        assert_eq!(ext.info_path, "WWidget-Info.plist");
        assert!(ext.bundle_id.is_none());
    }
}
