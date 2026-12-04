use std::collections::HashMap;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rule {
    pub action: String,
    #[serde(default)]
    pub os: Option<OsRule>,
    #[serde(default)]
    pub features: Option<HashMap<String, bool>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsRule {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

/// Evaluation context for Mojang version/library/argument rules.
#[derive(Debug, Clone)]
pub struct RuleContext {
    pub os_name: String,
    pub os_arch: String,
    pub os_version: String,
    pub features: HashMap<String, bool>,
}

impl RuleContext {
    pub fn current() -> Self {
        let os_name = match std::env::consts::OS {
            "windows" => "windows",
            "macos" => "osx",
            _ => "linux",
        }
        .to_string();

        let os_arch = match std::env::consts::ARCH {
            "x86" => "x86",
            "x86_64" => "x86_64",
            "aarch64" => "arm64",
            other => other,
        }
        .to_string();

        Self {
            os_name,
            os_arch,
            os_version: String::new(),
            features: HashMap::new(),
        }
    }

    pub fn with_feature(mut self, key: impl Into<String>, value: bool) -> Self {
        self.features.insert(key.into(), value);
        self
    }

    /// Returns `"64"` or `"32"` for resolving legacy `${arch}` in native classifiers.
    pub fn arch_bits(&self) -> &'static str {
        if self.os_arch == "x86" || self.os_arch == "arm" {
            "32"
        } else {
            "64"
        }
    }

    /// Evaluates Mojang rule list semantics:
    /// - Empty/missing rules => allowed.
    /// - Otherwise starts disallowed; each matching rule updates the verdict.
    pub fn allows(&self, rules: Option<&[Rule]>) -> bool {
        let Some(rules) = rules else {
            return true;
        };
        if rules.is_empty() {
            return true;
        }

        let mut allowed = false;
        for rule in rules {
            if self.matches_rule(rule) {
                allowed = rule.action == "allow";
            }
        }
        allowed
    }

    fn matches_rule(&self, rule: &Rule) -> bool {
        if let Some(os) = &rule.os {
            if let Some(name) = &os.name {
                if !name.eq_ignore_ascii_case(&self.os_name) {
                    return false;
                }
            }
            if let Some(arch) = &os.arch {
                if !arch_matches(arch, &self.os_arch) {
                    return false;
                }
            }
            if let Some(ver_pattern) = &os.version {
                if self.os_version.is_empty() {
                    return false;
                }
                if let Ok(re) = Regex::new(ver_pattern) {
                    if !re.is_match(&self.os_version) {
                        return false;
                    }
                } else {
                    return false;
                }
            }
        }

        if let Some(req_features) = &rule.features {
            for (k, expected) in req_features {
                let actual = self.features.get(k).copied().unwrap_or(false);
                if actual != *expected {
                    return false;
                }
            }
        }

        true
    }
}

fn arch_matches(rule_arch: &str, current_arch: &str) -> bool {
    let a = normalize_arch(rule_arch);
    let b = normalize_arch(current_arch);
    a == b
}

fn normalize_arch(arch: &str) -> &str {
    match arch.to_ascii_lowercase().as_str() {
        "x86" | "i386" | "i686" => "x86",
        "x86_64" | "amd64" | "x64" => "x86_64",
        "arm64" | "aarch64" => "arm64",
        "arm" | "arm32" => "arm",
        _ => arch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_allow_and_disallow_rules() {
        let ctx = RuleContext {
            os_name: "linux".into(),
            os_arch: "x86_64".into(),
            os_version: String::new(),
            features: HashMap::new(),
        };

        let rules = vec![
            Rule {
                action: "allow".into(),
                os: None,
                features: None,
            },
            Rule {
                action: "disallow".into(),
                os: Some(OsRule {
                    name: Some("osx".into()),
                    arch: None,
                    version: None,
                }),
                features: None,
            },
        ];
        assert!(ctx.allows(Some(&rules)));

        let osx_only = vec![Rule {
            action: "allow".into(),
            os: Some(OsRule {
                name: Some("osx".into()),
                arch: None,
                version: None,
            }),
            features: None,
        }];
        assert!(!ctx.allows(Some(&osx_only)));
    }

    #[test]
    fn evaluates_feature_rules() {
        let ctx = RuleContext::current().with_feature("has_custom_resolution", true);
        let mut features = HashMap::new();
        features.insert("has_custom_resolution".into(), true);
        let rules = vec![Rule {
            action: "allow".into(),
            os: None,
            features: Some(features),
        }];
        assert!(ctx.allows(Some(&rules)));
    }
}
