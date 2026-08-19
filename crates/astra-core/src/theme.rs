//! CSS-like theme engine.
//!
//! Deliberately a small subset: flat rules, one selector each, `property: value`
//! declarations. It is enough to drive colors, metrics and effects, and it keeps
//! hot-reload parsing cheap.

use std::collections::HashMap;
use std::path::Path;

pub type Rgba = [u8; 4];

#[derive(Debug, Default, Clone)]
pub struct StyleSheet {
    rules: HashMap<String, HashMap<String, String>>,
}

impl StyleSheet {
    pub fn parse(source: &str) -> Self {
        let mut rules: HashMap<String, HashMap<String, String>> = HashMap::new();
        let source = strip_comments(source);
        let mut rest = source.as_str();

        while let Some(open) = rest.find('{') {
            let selector = rest[..open].trim().to_owned();
            let Some(close) = rest[open..].find('}') else { break };
            let body = &rest[open + 1..open + close];

            if !selector.is_empty() {
                let entry = rules.entry(selector).or_default();
                for decl in body.split(';') {
                    if let Some((name, value)) = decl.split_once(':') {
                        entry.insert(name.trim().to_owned(), value.trim().to_owned());
                    }
                }
            }
            rest = &rest[open + close + 1..];
        }

        Self { rules }
    }

    pub fn load(path: &Path) -> std::io::Result<Self> {
        Ok(Self::parse(&std::fs::read_to_string(path)?))
    }

    pub fn raw(&self, selector: &str, property: &str) -> Option<&str> {
        self.rules.get(selector)?.get(property).map(String::as_str)
    }

    /// Numeric value, tolerating `px`, `%` and bare numbers.
    pub fn number(&self, selector: &str, property: &str) -> Option<f32> {
        let raw = self.raw(selector, property)?;
        raw.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim().parse().ok()
    }

    pub fn color(&self, selector: &str, property: &str) -> Option<Rgba> {
        parse_color(self.raw(selector, property)?)
    }

    pub fn boolean(&self, selector: &str, property: &str) -> Option<bool> {
        match self.raw(selector, property)? {
            "true" | "on" | "yes" | "1" => Some(true),
            "false" | "off" | "no" | "0" => Some(false),
            _ => None,
        }
    }

    pub fn string(&self, selector: &str, property: &str) -> Option<String> {
        Some(self.raw(selector, property)?.trim_matches(['"', '\'']).to_owned())
    }
}

fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// `#rgb`, `#rrggbb`, `#rrggbbaa`, or `rgba(r, g, b, a)`.
fn parse_color(raw: &str) -> Option<Rgba> {
    let raw = raw.trim();

    if let Some(hex) = raw.strip_prefix('#') {
        let expand = |c: u8| (c << 4) | c;
        let nibble = |i: usize| u8::from_str_radix(hex.get(i..i + 1)?, 16).ok();
        let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
        return match hex.len() {
            3 => Some([expand(nibble(0)?), expand(nibble(1)?), expand(nibble(2)?), 255]),
            6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
            8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
            _ => None,
        };
    }

    let args = raw.strip_prefix("rgba(").or_else(|| raw.strip_prefix("rgb("))?;
    let args = args.strip_suffix(')')?;
    let parts: Vec<&str> = args.split(',').map(str::trim).collect();
    let channel = |i: usize| parts.get(i)?.parse::<f32>().ok();
    let alpha = match parts.len() {
        4 => (channel(3)? * 255.0).clamp(0.0, 255.0) as u8,
        3 => 255,
        _ => return None,
    };
    Some([channel(0)? as u8, channel(1)? as u8, channel(2)? as u8, alpha])
}

pub const DEFAULT_CSS: &str = include_str!("../assets/theme.css");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rules_and_values() {
        let sheet = StyleSheet::parse(
            "/* c */ .bar { height: 32px; background: #1e1e2eff; blur: true }",
        );
        assert_eq!(sheet.number(".bar", "height"), Some(32.0));
        assert_eq!(sheet.color(".bar", "background"), Some([0x1e, 0x1e, 0x2e, 0xff]));
        assert_eq!(sheet.boolean(".bar", "blur"), Some(true));
    }

    #[test]
    fn parses_short_hex_and_rgba() {
        assert_eq!(parse_color("#f0a"), Some([0xff, 0x00, 0xaa, 255]));
        assert_eq!(parse_color("rgba(10, 20, 30, 0.5)"), Some([10, 20, 30, 127]));
    }
}
