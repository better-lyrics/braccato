pub trait Evaluate {
    type Value;
    type Error;
    fn error(&self, rest: &str, message: &str) -> Self::Error;
    fn atom(&mut self, token: &str, rest: &str) -> Result<Self::Value, Self::Error>;
    fn apply(
        &mut self,
        op: &str,
        left: Self::Value,
        right: Option<Self::Value>,
        rest: &str,
    ) -> Result<Self::Value, Self::Error>;
    fn host(&self) -> bool {
        false
    }
}

struct Parser<'a, 'b, E> {
    rest: &'a str,
    backend: &'b mut E,
    terms: u8,
}

pub fn parse<E: Evaluate>(source: &str, backend: &mut E) -> Result<E::Value, E::Error> {
    let mut parser = Parser { rest: source, backend, terms: 0 };
    let result = parser.expression(0)?;
    if !parser.rest.trim().is_empty() {
        return Err(parser.error("Unexpected formula token"));
    }
    Ok(result)
}

impl<'a, E: Evaluate> Parser<'a, '_, E> {
    fn error(&self, message: &str) -> E::Error {
        self.backend.error(self.rest, message)
    }
    fn eat(&mut self, s: &str) -> bool {
        self.rest = self.rest.trim_start();
        if let Some(rest) = self.rest.strip_prefix(s) {
            self.rest = rest;
            true
        } else {
            false
        }
    }
    fn expression(&mut self, precedence: u8) -> Result<E::Value, E::Error> {
        let mut lhs = self.primary()?;
        loop {
            self.rest = self.rest.trim_start();
            let Some((symbol, op, level)) = [
                (">=", "ge", 1),
                ("<=", "le", 1),
                ("==", "eq", 1),
                ("!=", "ne", 1),
                (">", "gt", 1),
                ("<", "lt", 1),
                ("+", "add", 2),
                ("-", "sub", 2),
                ("*", "mul", 3),
                ("/", "div", 3),
            ]
            .into_iter()
            .find(|(symbol, _, level)| *level > precedence && self.rest.starts_with(symbol)) else {
                break;
            };
            self.rest = &self.rest[symbol.len()..];
            let rhs = self.expression(level)?;
            lhs = self.backend.apply(op, lhs, Some(rhs), self.rest)?;
            if level == 1 {
                break;
            }
        }
        Ok(lhs)
    }

    fn primary(&mut self) -> Result<E::Value, E::Error> {
        self.terms += 1;
        if self.terms > 64 {
            return Err(self.error("Formula exceeds 64 terms"));
        }
        if self.eat("-") {
            let v = self.primary()?;
            return self.backend.apply("neg", v, None, self.rest);
        }
        if self.eat("calc(") || self.eat("(") {
            let v = self.expression(0)?;
            if !self.eat(")") {
                return Err(self.error("Expected )"));
            }
            return Ok(v);
        }
        let start = self.rest;
        if start.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '+') {
            self.rest =
                start.strip_prefix('+').unwrap_or(start).trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            if let Some(exp) = self.rest.strip_prefix(['e', 'E']) {
                let digits = exp.strip_prefix(['-', '+']).unwrap_or(exp);
                if digits.starts_with(|c: char| c.is_ascii_digit()) {
                    self.rest = digits.trim_start_matches(|c: char| c.is_ascii_digit())
                }
            }
            let unit = self.rest.trim_start();
            if unit.len() == self.rest.len()
                || ["deg", "ms", "s", "px", "em", "rem", "cqw", "vw", "vh", "%"].iter().any(|u| unit.starts_with(u))
            {
                self.rest = unit.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
            }
            return self.backend.atom(&start[..start.len() - self.rest.len()], self.rest);
        }
        self.rest = start.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '.');
        if self.rest == start {
            return Err(self.error("Expected a number, function or input"));
        }
        if let Some(rest) = start.strip_prefix("letter.syllable-index") {
            self.rest = rest;
        }
        let name = &start[..start.len() - self.rest.len()];
        let arity = match name {
            "sin" | "cos" | "abs" => 1,
            "min" | "max" => 2,
            "clamp" => 3,
            "log" | "hypot" if self.backend.host() => 2,
            _ => return self.backend.atom(name, self.rest),
        };
        if !self.eat("(") {
            return Err(self.error("Expected ( after function name"));
        }
        let mut arg = self.expression(0)?;
        if self.backend.host() && name == "clamp" {
            if !self.eat(",") {
                return Err(self.error("clamp expects three arguments"));
            }
            let value = self.expression(0)?;
            if !self.eat(",") {
                return Err(self.error("clamp expects three arguments"));
            }
            let upper = self.expression(0)?;
            let bounded = self.backend.apply("min", value, Some(upper), self.rest)?;
            arg = self.backend.apply("max", arg, Some(bounded), self.rest)?;
        } else if self.backend.host() && matches!(name, "min" | "max") {
            while self.eat(",") {
                let other = self.expression(0)?;
                arg = self.backend.apply(name, arg, Some(other), self.rest)?;
            }
        } else if arity == 1 {
            arg = self.backend.apply(name, arg, None, self.rest)?
        } else {
            for pos in 1..arity {
                if !self.eat(",") {
                    return Err(self.error(&format!("{name} expects {arity} arguments")));
                }
                let other = self.expression(0)?;
                let op = match (name, pos) {
                    ("clamp", 1) => "max",
                    ("clamp", 2) => "min",
                    _ => name,
                };
                arg = self.backend.apply(op, arg, Some(other), self.rest)?;
            }
        }
        if !self.eat(")") {
            return Err(self.error("Expected ) after function arguments"));
        }
        Ok(arg)
    }
}

pub use crate::formula::calculate;

impl Evaluate for &dyn Fn(&str) -> Option<f64> {
    type Value = f64;
    type Error = ();
    fn error(&self, _: &str, _: &str) {}
    fn host(&self) -> bool {
        true
    }
    fn atom(&mut self, token: &str, _: &str) -> Result<f64, ()> {
        self(token).ok_or(())
    }
    fn apply(&mut self, op: &str, a: f64, b: Option<f64>, _: &str) -> Result<f64, ()> {
        Ok(calculate(op, a, b.unwrap_or_default()))
    }
}

pub fn eval(expr: &str, mut literal: &dyn Fn(&str) -> Option<f64>) -> Option<f64> {
    parse(expr, &mut literal).ok()
}
