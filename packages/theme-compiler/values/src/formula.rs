macro_rules! instructions {
    (@fixed) => { false };
    (@fixed fixed) => { true };
    ($a:ident, $b:ident; inputs { $($input:ident => $name:literal $(, $fixed:ident)?;)* }
     unary { $($unary:ident => $one:literal => $u:expr,)* }
     binary { $($binary:ident => $two:literal => $v:expr,)* }) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum Op {
            Literal(f32),
            Cue(usize),
            $($input,)*
            Word,
            Part,
            $($unary,)*
            $($binary,)*
        }

        const INPUTS: &[(&str, Op)] = &[
            $(($name, Op::$input),)*
            ("highlight.progress", Op::Highlight),
            ("expression.pitch", Op::Cue(3)),
            ("word.progress", Op::Word),
            ("syllable.progress", Op::Part),
            ("letter.progress", Op::Part),
        ];

        pub fn calculate(token: &str, $a: f64, $b: f64) -> f64 {
            match token {
                $($one => $u,)*
                $($two => $v,)*
                "log" => $a.log($b),
                "hypot" => $a.hypot($b),
                _ => unreachable!(),
            }
        }

        impl Op {
            pub fn fixed(self) -> bool {
                match self {
                    Self::Literal(_) => true,
                    $(Self::$input => instructions!(@fixed $($fixed)?),)*
                    _ => self.arity() > 0,
                }
            }

            #[inline]
            pub fn evaluate(self, $a: f32, $b: f32) -> f32 {
                match self {
                    $(Self::$unary => $u,)*
                    $(Self::$binary => $v,)*
                    _ => unreachable!(),
                }
            }

            pub fn arity(self) -> usize {
                match self {
                    $(Self::$unary)|* => 1,
                    $(Self::$binary)|* => 2,
                    _ => 0,
                }
            }

            fn parse(token: &str) -> Option<Self> {
                Some(match token {
                    $($one => Self::$unary,)*
                    $($two => Self::$binary,)*
                    "pi" => Self::Literal(std::f32::consts::PI),
                    _ => {
                        if let Some(i) = CUES.iter().position(|&name| name == token) {
                            Self::Cue(i)
                        } else if let Some((_, op)) = INPUTS.iter().find(|(name, _)| *name == token) {
                            *op
                        } else {
                            Self::Literal(crate::scalar(token)?)
                        }
                    }
                })
            }
        }
    };
}

instructions! { a, b;
    inputs {
        Time => "time";
        Width => "viewport.width";
        Height => "viewport.height";
        Velocity => "scroll.velocity";
        Rate => "playback.rate";
        Distance => "line.distance";
        Line => "line.progress";
        LineDuration => "line.duration", fixed;
        LineElapsed => "line.elapsed";
        WordDuration => "word.duration", fixed;
        WordElapsed => "word.elapsed";
        PartDuration => "syllable.duration", fixed;
        PartElapsed => "syllable.elapsed";
        WordLetter => "letter.index", fixed;
        SyllableLetter => "letter.syllable-index", fixed;
        LetterDuration => "letter.duration", fixed;
        Words => "line.words", fixed;
        WordIndex => "word.index", fixed;
        Syllables => "word.syllables", fixed;
        WordLetters => "word.letters", fixed;
        SyllableIndex => "syllable.index", fixed;
        SyllableLetters => "syllable.letters", fixed;
        Position => "letter.position", fixed;
        Highlight => "letter.highlight";
        Start => "highlight.start", fixed;
        End => "highlight.end", fixed;
        Duration => "highlight.duration", fixed;
        Elapsed => "highlight.elapsed";
    }
    unary {
        Neg => "neg" => -a,
        Abs => "abs" => a.abs(),
        Sin => "sin" => a.sin(),
        Cos => "cos" => a.cos(),
    }
    binary {
        Lt => "lt" => u8::from(a < b) as _,
        Le => "le" => u8::from(a <= b) as _,
        Gt => "gt" => u8::from(a > b) as _,
        Ge => "ge" => u8::from(a >= b) as _,
        Eq => "eq" => u8::from(a == b) as _,
        Ne => "ne" => u8::from(a != b) as _,
        Add => "add" => a + b,
        Sub => "sub" => a - b,
        Mul => "mul" => a * b,
        Div => "div" => a / b,
        Min => "min" => a.min(b),
        Max => "max" => a.max(b),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Property {
    Scalar,
    Timing(usize),
    Advance,
    Spacing(bool),
    Timeline,
    Condition,
    Weight,
    Opacity,
    Glow,
    Gain,
    GlowRadius,
    Scale,
    ScaleX,
    ScaleY,
    X(bool),
    Y(bool),
    Blur,
    Sepia,
    Hue,
    Saturate,
    Brightness,
}

pub const STACK: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub property: Property,
    pub relative: bool,
    pub ops: Vec<Op>,
    pub uses_cues: bool,
}
impl Code {
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > 4096 {
            return None;
        }
        let mut tokens = text.trim().strip_prefix("formula(")?.strip_suffix(')')?.split_whitespace();
        let name = tokens.next()?;
        let relative = name.starts_with('+');
        let name = name.strip_prefix('+').unwrap_or(name);
        let unit = tokens.next()?;
        let property = Property::parse(name, unit)?;
        let mut ops = Vec::new();
        let mut depth = 0;
        let mut uses_cues = false;
        use Op::*;
        for token in tokens {
            if ops.len() >= 128 {
                return None;
            }
            let op = Op::parse(token)?;
            uses_cues |= matches!(op, Cue(_));
            let arity = op.arity();
            if depth < arity {
                return None;
            }
            depth = depth - arity + 1;
            if depth > STACK {
                return None;
            }
            ops.push(op);
        }
        (depth == 1).then_some(Self { property, relative, ops, uses_cues })
    }
}
impl Property {
    pub fn parse(name: &str, unit: &str) -> Option<Self> {
        use Property::*;
        let property = match (name, unit) {
            ("duration", "number") => Timing(0),
            ("delay", "number") => Timing(1),
            ("stagger", "number") => Timing(2),
            ("animation-timeline", "number") => Timeline,
            ("value", "number" | "px" | "em") => Scalar,
            ("width", "number") => Advance,
            ("letter-spacing", "px" | "em") => Spacing(unit == "em"),
            ("when", "number") => Condition,
            ("font-weight", "number") => Weight,
            ("opacity", "number") => Opacity,
            ("glow", "number") => Glow,
            ("hdr-gain", "number") => Gain,
            ("glow-radius", "px") => GlowRadius,
            ("scale", "number") => Scale,
            ("scale-x", "number") => ScaleX,
            ("scale-y", "number") => ScaleY,
            ("translate-x", "px" | "em") => X(unit == "em"),
            ("translate-y", "px" | "em") => Y(unit == "em"),
            ("blur", "px" | "number") => Blur,
            ("sepia", "number") => Sepia,
            ("hue-rotate", "number") => Hue,
            ("saturate", "number") => Saturate,
            ("brightness", "number") => Brightness,
            _ => return None,
        };
        Some(property)
    }
}
pub const CUES: [&str; 3] = ["expression.intensity", "expression.emphasis", "expression.stretch"];

pub fn inputs(target: &str) -> impl Iterator<Item = &'static str> + '_ {
    INPUTS
        .iter()
        .map(|&(name, _)| name)
        .filter(move |input| match input.split_once('.').map(|(scope, _)| scope) {
            Some("word") => matches!(target, "word" | "syllable" | "letter"),
            Some("syllable") => matches!(target, "syllable" | "letter"),
            Some("letter" | "highlight") => target == "letter",
            _ => true,
        })
        .chain(CUES)
}
