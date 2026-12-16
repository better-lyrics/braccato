//! Postfix programs emitted by the lyrics compiler. CSS is untrusted, so check
//! stack depth, arity and instruction count once, before sampling any frames.
use crate::{
    animation::{Expression, Pose},
    song::Line,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    pub distance: f32,
    pub line: f32,
    pub word: f32,
    pub part: f32,
    pub cues: [f32; 3],
}

impl Inputs {
    pub fn for_line(line: &Line, lyric: f32, distance: f32, cues: bool) -> Self {
        let elapsed = lyric - line.start_s;
        let mut inputs = Self {
            distance: distance.clamp(-32., 32.),
            line: (elapsed / line.duration_s.max(0.001)).clamp(0., 1.),
            ..Self::default()
        };
        if cues && (0.0..=line.duration_s).contains(&elapsed) {
            if let Some(p) = line
                .parts
                .iter()
                .find(|p| !p.background && p.expression.is_some() && p.start_s <= lyric && lyric < p.end_s())
            {
                inputs.cues = Self::channels(p.expression.as_ref(), (lyric - p.start_s) / p.duration_s);
            }
        }
        inputs
    }

    pub fn channels(expression: Option<&Expression>, progress: f32) -> [f32; 3] {
        let Some(e) = expression else { return [0.; 3] };
        ["intensity", "emphasis", "stretch"].map(|key| e.value(key, progress).unwrap_or(0.).clamp(0., 1.))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Literal(f32),
    Distance,
    Line,
    Word,
    Part,
    Cue(usize),
    Neg,
    Abs,
    Sin,
    Cos,
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Property {
    Weight,
    Opacity,
    Glow,
    Scale,
    ScaleX,
    ScaleY,
    X(bool),
    Y(bool),
    Blur,
    Saturate,
    Brightness,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    property: Property,
    ops: Vec<Op>,
    pub uses_cues: bool,
}

const STACK: usize = 64;

impl Program {
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > 4096 {
            return None;
        }
        let mut tokens = text.trim().strip_prefix("formula(")?.strip_suffix(')')?.split_whitespace();
        let name = tokens.next()?;
        let unit = tokens.next()?;
        use Property::*;
        let property = match (name, unit) {
            ("font-weight", "number") => Weight,
            ("opacity", "number") => Opacity,
            ("glow", "number") => Glow,
            ("scale", "number") => Scale,
            ("scale-x", "number") => ScaleX,
            ("scale-y", "number") => ScaleY,
            ("translate-x", "px" | "em") => X(unit == "em"),
            ("translate-y", "px" | "em") => Y(unit == "em"),
            ("blur", "px" | "number") => Blur,
            ("saturate", "number") => Saturate,
            ("brightness", "number") => Brightness,
            _ => return None,
        };
        let mut ops = Vec::new();
        let mut depth = 0;
        let mut uses_cues = false;
        use Op::*;
        for token in tokens {
            if ops.len() >= 128 {
                return None;
            }
            let op = match token {
                "line.distance" => Distance,
                "line.progress" => Line,
                "word.progress" => Word,
                "syllable.progress" | "cluster.progress" | "letter.progress" => Part,
                "expression.intensity" => Cue(0),
                "expression.emphasis" => Cue(1),
                "expression.stretch" => Cue(2),
                "neg" => Neg,
                "abs" => Abs,
                "sin" => Sin,
                "cos" => Cos,
                "add" => Add,
                "sub" => Sub,
                "mul" => Mul,
                "div" => Div,
                "min" => Min,
                "max" => Max,
                "pi" => Literal(std::f32::consts::PI),
                _ => Literal(token.parse::<f32>().ok().filter(|n| n.is_finite())?),
            };
            uses_cues |= matches!(op, Cue(_));
            let arity = match op {
                Neg | Abs | Sin | Cos => 1,
                Add | Sub | Mul | Div | Min | Max => 2,
                _ => 0,
            };
            if depth < arity {
                return None;
            }
            depth = depth - arity + 1;
            if depth > STACK {
                return None;
            }
            ops.push(op);
        }
        (depth == 1).then_some(Self { property, ops, uses_cues })
    }

    pub fn animates_weight(&self) -> bool {
        self.property == Property::Weight
    }

    pub fn eval(&self, inputs: Inputs) -> Option<f32> {
        use Op::*;
        let mut stack = [0_f32; STACK];
        let mut n = 0;
        for &op in &self.ops {
            let value = match op {
                Literal(x) => x,
                Distance => inputs.distance,
                Line => inputs.line,
                Word => inputs.word,
                Part => inputs.part,
                Cue(i) => inputs.cues[i],
                Neg | Abs | Sin | Cos => {
                    n -= 1;
                    let x = stack[n];
                    match op {
                        Neg => -x,
                        Abs => x.abs(),
                        Sin => x.sin(),
                        _ => x.cos(),
                    }
                }
                _ => {
                    n -= 2;
                    let (a, b) = (stack[n], stack[n + 1]);
                    match op {
                        Add => a + b,
                        Sub => a - b,
                        Mul => a * b,
                        Div => a / b,
                        Min => a.min(b),
                        _ => a.max(b),
                    }
                }
            };
            if !value.is_finite() {
                return None;
            }
            stack[n] = value;
            n += 1;
        }
        let value = stack[0];
        if value.abs() > 1e6 {
            return None;
        }
        use Property::*;
        Some(match self.property {
            Weight => value.clamp(1., 1000.),
            Opacity => value.clamp(0., 1.),
            Glow => value.clamp(0., 4.),
            Blur => value.clamp(0., 128.),
            Saturate | Brightness => value.clamp(0., 100.),
            Scale | ScaleX | ScaleY => value.clamp(-100., 100.),
            X(_) | Y(_) => value,
        })
    }

    pub fn pose(&self, inputs: Inputs) -> Pose {
        let Some(v) = self.eval(inputs) else { return Pose::REST };
        let mut p = Pose::REST;
        use Property::*;
        match self.property {
            Weight => p.weight = Some(v),
            Opacity => p.alpha = v,
            Glow => p.glow = v,
            Scale => {
                p.motion.sx = v;
                p.motion.sy = v;
            }
            ScaleX => p.motion.sx = v,
            ScaleY => p.motion.sy = v,
            X(true) => p.motion.tx_em = v,
            X(false) => p.motion.tx_px = v,
            Y(true) => p.motion.ty_em = v,
            Y(false) => p.motion.ty_px = v,
            _ => (),
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Effect, EffectList, LineDistance};

    #[test]
    fn mixed_focus_samples_neighbouring_stops_with_the_same_progress_and_cue() {
        let program = Program::parse("formula(font-weight number 500 line.distance abs 80 mul sub 200 line.progress mul expression.intensity mul add 190 max 800 min)").unwrap();
        let list = EffectList { program: Some(program), ..Default::default() };
        let effect = Effect { before: list.clone(), after: list };
        let at = |lines, line, intensity| {
            effect.at(LineDistance {
                lines,
                seconds: 0.,
                inputs: Inputs { line, cues: [intensity, 0., 0.], ..Default::default() },
            })
        };
        assert_eq!(at(1.5, 0.5, 0.8), Some(460.));
        assert_eq!(at(-1.5, 0., 0.8), Some(380.));
        assert_eq!(at(5., 0., 0.), Some(190.));
        assert_eq!(at(1.5, 0.5, 0.8), Some(460.));
    }

    #[test]
    fn malformed_or_undefined_programs_cannot_poison_a_pose() {
        for code in
            ["add", "0 neg mul", "1 2", "NaN", "unknown", &"1 ".repeat(65), &format!("1 {}", "neg ".repeat(128))]
        {
            assert!(Program::parse(&format!("formula(scale number {code})")).is_none());
        }
        let p = Program::parse("formula(scale number line.progress word.progress div)").unwrap();
        assert_eq!(p.pose(Inputs::default()).motion, Pose::REST.motion);
        assert_eq!(p.pose(Inputs { line: 0.75, word: 0.5, ..Default::default() }).motion.sx, 1.5);
    }
}
