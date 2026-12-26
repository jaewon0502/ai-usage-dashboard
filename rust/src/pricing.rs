//! The rate card in `rates.json`.
//! Costs are current list-price equivalents, never invoices.

use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// Token counts in the fixed order: input, cached, write_5m, write_1h, write_unknown, output.
pub type Components = [i64; 6];

type Card = HashMap<String, Vec<Option<f64>>>;

#[derive(Deserialize)]
pub struct Rates {
    pub verified_at: String,
    pub sources: Value,
    aliases: HashMap<String, String>,
    openai: Card,
    anthropic: Card,
    xai: Card,
    /// model -> [prompt threshold, input multiplier, output multiplier]
    anthropic_long: HashMap<String, [f64; 3]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Price {
    pub usd: Option<f64>,
    pub matched: i64,
    pub unpriced: i64,
    pub long_context: bool,
}

/// `claude-haiku-4-5-20251001` -> `claude-haiku-4-5`
fn undated(model: &str) -> &str {
    match model.rsplit_once('-') {
        Some((base, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => model,
    }
}

impl Rates {
    /// The rate card in `folder` when there is one, else the one built in.
    pub fn load(folder: &Path) -> Result<Self, String> {
        let path = folder.join("rates.json");
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Self::parse(include_str!("../../rates.json"))
            }
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let rates: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        for (name, card) in [
            ("openai", &rates.openai),
            ("anthropic", &rates.anthropic),
            ("xai", &rates.xai),
        ] {
            if let Some((model, _)) = card.iter().find(|(_, row)| row.len() != 5) {
                return Err(format!("{name}/{model} must have 5 values"));
            }
        }
        Ok(rates)
    }

    pub fn for_model(&self, model: &str) -> Option<(&'static str, &[Option<f64>])> {
        let model = undated(model);
        let model = self.aliases.get(model).map_or(model, String::as_str);
        [
            ("openai", &self.openai),
            ("anthropic", &self.anthropic),
            ("xai", &self.xai),
        ]
        .into_iter()
        .find_map(|(name, card)| card.get(model).map(|row| (name, row.as_slice())))
    }

    pub fn price(&self, model: &str, tokens: &Components) -> Price {
        let total: i64 = tokens.iter().sum();
        let Some((provider, r)) = self.for_model(model) else {
            return Price {
                usd: None,
                matched: 0,
                unpriced: total,
                long_context: false,
            };
        };
        let prompt = (total - tokens[5]) as f64;
        let (long, input_x, output_x) = match provider {
            "openai" => (r[4].is_some_and(|t| prompt > t), 2.0, 1.5),
            "xai" => (r[4].is_some_and(|t| prompt >= t), 2.0, 2.0),
            _ => match self.anthropic_long.get(undated(model)) {
                Some(&[threshold, i, o]) => (prompt > threshold, i, o),
                None => (false, 1.0, 1.0),
            },
        };
        let (input_x, output_x) = if long {
            (input_x, output_x)
        } else {
            (1.0, 1.0)
        };
        // An unknown cache lifetime has no rate at Anthropic, so it stays unpriced.
        let [w5, w1, unknown, output] = if provider == "anthropic" {
            [r[2], r[3], None, r[4]]
        } else {
            [r[2], r[2], r[2], r[3]]
        };
        let (mut matched, mut value) = (0, 0.0);
        for (count, rate, x) in [
            (tokens[0], r[0], input_x),
            (tokens[1], r[1], input_x),
            (tokens[2], w5, input_x),
            (tokens[3], w1, input_x),
            (tokens[4], unknown, input_x),
            (tokens[5], output, output_x),
        ] {
            if let Some(rate) = rate {
                matched += count;
                value += count as f64 * (rate * x);
            }
        }
        Price {
            usd: (matched > 0).then_some(value / 1e6),
            matched,
            unpriced: total - matched,
            long_context: long,
        }
    }
}

#[cfg(test)]
pub fn card() -> Rates {
    Rates::parse(include_str!("../../rates.json")).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usd(model: &str, tokens: Components) -> f64 {
        card().price(model, &tokens).usd.unwrap()
    }

    #[test]
    fn current_models_are_priced() {
        let m = 1_000_000;
        assert!((usd("claude-opus-5-6", [m, m, m, m, 0, m]) - 37.2).abs() < 1e-9);
        assert!((usd("claude-sonnet-5-6", [m, 0, 0, 0, 0, m]) - 12.0).abs() < 1e-9);
        assert!((usd("claude-fable-5-2", [0, m, 0, 0, 0, 0]) - 0.2).abs() < 1e-9);
        assert!((usd("gpt-6.2-astra", [100_000, 0, 0, 0, 0, 0]) - 0.8).abs() < 1e-9);
    }

    #[test]
    fn long_context_boundaries() {
        let c = card();
        assert!(
            !c.price("gpt-6-astra", &[272_000, 0, 0, 0, 0, 1])
                .long_context
        );
        assert!(
            c.price("gpt-6-astra", &[272_001, 0, 0, 0, 0, 1])
                .long_context
        );
        assert!(c.price("grok-4.6", &[200_000, 0, 0, 0, 0, 1]).long_context);
        assert!((usd("claude-haiku-5-5", [0, 100_001, 0, 0, 0, 0]) - 0.005_000_05).abs() < 1e-12);
    }

    #[test]
    fn unknown_parts_stay_unpriced() {
        let c = card();
        assert_eq!(c.price("mystery", &[1, 2, 3, 0, 0, 4]).unpriced, 10);
        assert_eq!(c.price("mystery", &[1, 0, 0, 0, 0, 0]).usd, None);
        let p = c.price("claude-haiku-4-5-20251001", &[10, 0, 0, 0, 7, 0]);
        assert_eq!((p.matched, p.unpriced), (10, 7));
        assert_eq!(
            c.price("gpt-daybreak-blue-latest", &[1, 0, 0, 0, 0, 0])
                .matched,
            1
        );
    }
}
