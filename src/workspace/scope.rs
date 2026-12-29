//! Literal, repository-relative paths. Keep the operator's rules with the
//! run so that resumes and forks cannot silently widen access.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Scope {
    pub exclude: Vec<String>,
}

fn validate_rules(rules: &[String]) -> Result<()> {
    ensure!(
        rules.len() <= 128 && rules.iter().map(String::len).sum::<usize>() <= 4096,
        "use at most 128 paths and 4096 bytes per path option"
    );
    for rule in rules {
        let mut components = Path::new(rule).components();
        ensure!(
            !rule.contains(['\\', '*', '?', '[', ']'])
                && !rule.chars().any(char::is_control)
                && components
                    .clone()
                    .any(|c| matches!(c, Component::Normal(_)))
                && components.all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
            "expected a literal repository-relative path, got {rule:?}"
        );
    }
    Ok(())
}

fn matches(path: &str, rules: &[String]) -> bool {
    rules.iter().any(|rule| {
        let rule = Path::new(rule);
        Path::new(path).starts_with(rule.strip_prefix(".").unwrap_or(rule))
    })
}

impl Scope {
    pub fn validate(&self) -> Result<()> {
        validate_rules(&self.exclude)
    }

    pub fn excludes(&self, path: &str) -> bool {
        matches(path, &self.exclude)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_match_whole_components() -> Result<()> {
        let scope = Scope {
            exclude: vec![".//private/".into(), "a/file".into()],
        };
        scope.validate()?;
        assert!(scope.excludes("private/a"));
        assert!(scope.excludes("a/file"));
        assert!(!scope.excludes("private-key"));
        assert!(!scope.excludes("a/filename"));
        for invalid in ["", ".", "/etc", "../a", "a/../b", "a/*", "a\\b", "*.db"] {
            assert!(validate_rules(&[invalid.into()]).is_err());
        }
        Ok(())
    }
}
