use crate::diagnostic::{error, Issue, Result};
use crate::parser::Field;
use lyrics_values::math::{self, Evaluate};

pub use lyrics_values::formula::{inputs, CUES};

// Single-axis formulas stay on the existing sampled curves. For independent
// inputs, emit bounded postfix instructions instead of a multidimensional grid.
pub fn needs_program(value: &str, axis: &str) -> bool {
    // A comparison is a step. Interpolating a sampled curve would smooth it.
    value.contains(['<', '>', '='])
        || value
            .split(|c: char| !c.is_ascii_alphabetic() && c != '.')
            .any(|name| {
                name == "time" || (name != axis && name.contains('.') && !name.starts_with('.'))
            })
}

// In program mode a constant has one value and a dynamic operand has
// none. This keeps constant arithmetic available for compile-time diagnostics.
struct Term {
    values: Vec<f64>,
    unit: &'static str,
}

impl Term {
    fn wire_unit(&self) -> &'static str {
        if self.unit.is_empty() {
            "number"
        } else {
            self.unit
        }
    }
}

struct Formula<'a> {
    field: &'a Field,
    target: &'a str,
    axis: Option<&'a str>,
    code: Vec<String>,
    samples: &'a [f64],
}

impl Formula<'_> {
    fn emit(&mut self, token: &str) {
        if self.axis.is_none() {
            self.code.push(token.to_owned());
        }
    }
}

impl Evaluate for Formula<'_> {
    type Value = Term;
    type Error = Issue;

    fn error(&self, rest: &str, msg: &str) -> Issue {
        let start = self.field.at.end.saturating_sub(rest.len());
        let len = rest.chars().next().map_or(0, char::len_utf8);
        error(&(start..start + len), "LY006", msg)
    }
    fn atom(&mut self, token: &str, rest: &str) -> Result<Term> {
        if self.axis == Some(token)
            || self.axis.is_none() && inputs(self.target).any(|name| name == token)
        {
            self.emit(token);
            return Ok(Term {
                values: self.samples.into(),
                unit: "",
            });
        }
        if token == "pi" {
            self.emit(token);
            return Ok(Term {
                values: vec![std::f64::consts::PI; self.samples.len().max(1)],
                unit: "",
            });
        }
        if token.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let end = self.field.at.end.saturating_sub(rest.len());
            return Err(error(
                &(end.saturating_sub(token.len())..end),
                "LY006",
                format!("Unknown input or function “{token}”"),
            )
            .help(format!(
                "Available inputs are {}.",
                inputs(self.target).collect::<Vec<_>>().join(", ")
            )));
        }
        let (n, unit) = lyrics_values::dimension(token)
            .ok_or_else(|| self.error(rest, "Number out of range"))?;
        if n.abs() > f32::MAX as f64 || n != 0. && n as f32 == 0. {
            return Err(self.error(rest, "Number out of range"));
        }
        let (n, unit) = match unit {
            "deg" | "" => (n, ""),
            "ms" | "s" => (lyrics_values::milliseconds(n, unit).unwrap(), ""),
            "%" => (n / 100., ""),
            "px" => (n, "px"),
            "em" => (n, "em"),
            _ => {
                return Err(self.error(
                    &self.field.value[self.field.value.len() - rest.len() - unit.len()..],
                    "Unexpected formula token",
                ))
            }
        };
        if self.axis.is_none() {
            if !(n as f32).is_finite() {
                return Err(self
                    .field
                    .invalid("Formula exceeds the renderer's evaluation limits."));
            }
            self.code.push((n as f32).to_string())
        }
        Ok(Term {
            values: vec![n; self.samples.len().max(1)],
            unit,
        })
    }

    fn apply(&mut self, op: &str, mut lhs: Term, rhs: Option<Term>, rest: &str) -> Result<Term> {
        self.emit(op);
        let Some(rhs) = rhs else {
            if matches!(op, "sin" | "cos") && !lhs.unit.is_empty() {
                return Err(self.error(rest, "Angles must be unitless"));
            }
            for a in &mut lhs.values {
                *a = math::calculate(op, *a, 0.);
            }
            return Ok(lhs);
        };
        match op {
            "mul" | "div" => {
                if !rhs.unit.is_empty() {
                    if op == "div" || !lhs.unit.is_empty() {
                        return Err(self.error(rest, "Use a unitless factor or divisor"));
                    }
                    lhs.unit = rhs.unit;
                }
                if op == "div" && self.axis.is_none() && rhs.values.first() == Some(&0.) {
                    return Err(self.error(rest, "Division by zero"));
                }
            }
            _ if lhs.unit != rhs.unit => {
                return Err(self.error(
                    rest,
                    match op {
                        "add" | "sub" => "Use matching units for addition and subtraction",
                        "min" | "max" => "Use matching units for function arguments",
                        _ => "Use matching units for comparisons",
                    },
                ))
            }
            "add" | "sub" | "min" | "max" => {}
            _ => lhs.unit = "",
        }
        if rhs.values.is_empty() {
            lhs.values.clear()
        }
        for (a, b) in lhs.values.iter_mut().zip(rhs.values) {
            *a = math::calculate(op, *a, b);
        }
        Ok(lhs)
    }
}

fn parse(
    field: &Field,
    target: &str,
    axis: Option<&str>,
    samples: &[f64],
) -> Result<(Term, Vec<String>)> {
    if field.value.len() > 1024 {
        return Err(field.invalid("Formula exceeds 1024 bytes."));
    }
    let mut formula = Formula {
        field,
        target,
        axis,
        code: Vec::new(),
        samples,
    };
    let mut term = math::parse(&field.value, &mut formula)?;
    if term.unit.is_empty()
        && term.values == [0.]
        && matches!(
            field.name.as_str(),
            "translate-x" | "translate-y" | "letter-spacing" | "glow-radius"
        )
    {
        term.unit = "px";
    }

    if lyrics_values::formula::Property::parse(&field.name, term.wire_unit()).is_none() {
        return Err(field.invalid("Use px or em for translations, px for blur or glow radius and unitless factors elsewhere."));
    };
    Ok((term, formula.code))
}

pub fn program(field: &Field, target: &str) -> Result<String> {
    let (term, code) = parse(field, target, None, &[])?;
    let unit = term.wire_unit();
    Ok(format!("formula({} {unit} {})", field.name, code.join(" ")))
}

impl Field {
    pub fn program(&self, name: &str, value: &str, target: &str) -> Result<String> {
        program(
            &Field {
                name: name.into(),
                value: value.into(),
                ..self.clone()
            },
            target,
        )
    }
    pub fn motion_program(&self, target: &str, combined: Option<&str>) -> Result<String> {
        match combined {
            None => program(self, target),
            Some(value) => {
                Ok(self
                    .program(&self.name, value, target)?
                    .replacen("formula(", "formula(+", 1))
            }
        }
    }
}

pub fn sample(field: &Field, input: &str, samples: &[f64]) -> Result<Vec<String>> {
    let (term, _) = parse(
        field,
        input.split('.').next().unwrap(),
        Some(input),
        samples,
    )?;
    term.values
        .into_iter()
        .zip(samples)
        .map(|(v, x)| {
            if !v.is_finite() || v.abs() > 1e6 {
                return Err(field.invalid(format!("Value out of range at {input} = {x}.")));
            }
            let n = (v * 1e5).round() / 1e5;
            Ok(format!("{}{}", if n == 0. { 0. } else { n }, term.unit))
        })
        .collect()
}
