//! Literal, repository-relative paths. Keep the operator's rules with the
//! run so that resumes and forks cannot silently widen access.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Scope {
    pub exclude: Vec<String>,
    pub allow_write: Vec<String>,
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
        validate_rules(&self.exclude)?;
        validate_rules(&self.allow_write)
    }

    pub fn writable(&self, path: &str) -> bool {
        !self.excludes(path) && (self.allow_write.is_empty() || matches(path, &self.allow_write))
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
            allow_write: vec!["a/".into(), "b/c".into()],
        };
        scope.validate()?;
        assert!(scope.excludes("private/a"));
        assert!(scope.excludes("a/file"));
        assert!(!scope.excludes("private-key"));
        assert!(!scope.excludes("a/filename"));
        assert!(!scope.writable("a/file"));
        assert!(scope.writable("a/filename"));
        assert!(scope.writable("b/c"));
        assert!(!scope.writable("b/copy"));
        for invalid in ["", ".", "/etc", "../a", "a/../b", "a/*", "a\\b", "*.db"] {
            assert!(validate_rules(&[invalid.into()]).is_err());
        }
        Ok(())
    }
}
