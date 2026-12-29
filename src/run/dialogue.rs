//! Only completed, visible pairs can cross a turn boundary. Tool receipts,
//! partial generations and provider-specific continuation fields stay behind.
use crate::tools::clip;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Dialogue(Vec<Pair>);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Pair {
    user: String,
    answer: String,
}

impl Dialogue {
    pub fn remember(&mut self, user: &str, answer: &str) {
        if user.trim().is_empty() || answer.trim().is_empty() {
            return;
        }
        self.0.push(Pair {
            user: clip(user, 4096),
            answer: clip(answer, 8192),
        });
        let mut bytes = 0;
        let count = self
            .0
            .iter()
            .rev()
            .take(16)
            .take_while(|p| {
                bytes += p.user.len() + p.answer.len();
                bytes <= 24 * 1024
            })
            .count();
        self.0.drain(..self.0.len() - count);
    }

    pub fn pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|p| (p.user.as_str(), p.answer.as_str()))
    }

    pub fn messages(&self) -> impl Iterator<Item = Value> + '_ {
        self.pairs().flat_map(|(user, answer)| {
            [
                json!({"role":"user", "content":user}),
                json!({"role":"assistant", "content":answer}),
            ]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_complete_pairs_and_shortens_large_grapheme_input_safely() {
        let mut history = Dialogue::default();
        history.remember("ignored", " ");
        for i in 0..20 {
            history.remember(&i.to_string(), "ok");
        }
        assert_eq!(history.pairs().count(), 16);
        assert_eq!(history.pairs().next(), Some(("4", "ok")));
        for _ in 0..2 {
            history.remember(&"中".repeat(9000), &"文".repeat(9000));
        }
        assert_eq!(history.pairs().count(), 1);
        assert!(history.pairs().next().unwrap().1.ends_with('文'));
    }
}
