use crate::{dimension, read_color};

#[derive(Debug)]
pub struct Failure<'a> {
    pub token: &'a str,
    pub message: String,
    pub replacement: Option<String>,
}

impl<'a> Failure<'a> {
    pub fn expected(token: &'a str, expected: &str) -> Self {
        Self::new(token, format!("Expected {expected}, found `{token}`"))
    }

    pub fn new(token: &'a str, message: String) -> Self {
        Self { token, message, replacement: None }
    }

    pub fn suggest(mut self, replacement: Option<String>) -> Self {
        if let Some(name) = &replacement {
            self.message.push_str(&format!(". Did you mean `{name}`?"));
        }
        self.replacement = replacement;
        self
    }

    pub fn unit(value: &'a str, expected: &str, units: &[&str]) -> Self {
        let Some((_, unit)) = dimension(value) else { return Self::expected(value, expected) };
        if unit.is_empty() || units.contains(&unit) {
            return Self::expected(value, expected);
        }
        let failure = Self::expected(unit, expected);
        let typo = closest(unit, units.iter().copied()).filter(|name| {
            unit.len() >= 2
                && (unit.len() == name.len() && name.bytes().all(|b| unit.as_bytes().contains(&b))
                    || unit.len() > name.len() && unit.as_bytes().windows(2).any(|pair| pair[0] == pair[1]))
        });
        failure.suggest(typo)
    }
}

pub fn closest<'a>(token: &str, choices: impl Iterator<Item = &'a str>) -> Option<String> {
    if token.len() > 64 {
        return None;
    }
    let mut matches = choices.filter(|name| strsim::osa_distance(token, name) == 1);
    let first = matches.next()?;
    matches.next().is_none().then(|| first.into())
}

pub fn color(token: &str) -> Failure<'_> {
    if let Some(hex) = token.strip_prefix('#') {
        if let Some(i) = hex.find(|c: char| !c.is_ascii_hexdigit()) {
            let bad = &hex[i..];
            return Failure::expected(&bad[..bad.chars().next().unwrap().len_utf8()], "a hexadecimal digit");
        }
        return Failure::expected(hex, "3, 4, 6 or 8 hexadecimal digits");
    }
    let error = Failure::new(token, format!("Unknown color `{token}`"));
    if !(3..=22).contains(&token.len()) || !token.bytes().all(|c| c.is_ascii_alphabetic()) {
        return error;
    }
    let lower = token.to_ascii_lowercase();
    let mut found = None;
    for i in 0..=lower.len() {
        let (head, tail) = lower.split_at(i);
        let mut check = |s: String| {
            if read_color(&s).is_some() {
                if found.as_ref().is_some_and(|other| *other != s) {
                    return false;
                }
                found = Some(s);
            }
            true
        };
        if tail.len() >= 2 && !check(format!("{head}{}{}{}", &tail[1..2], &tail[..1], &tail[2..])) {
            return error;
        }
        if !tail.is_empty() && !check(format!("{head}{}", &tail[1..])) {
            return error;
        }
        for c in 'a'..='z' {
            if !check(format!("{head}{c}{tail}")) || !tail.is_empty() && !check(format!("{head}{c}{}", &tail[1..])) {
                return error;
            }
        }
    }
    error.suggest(found)
}
