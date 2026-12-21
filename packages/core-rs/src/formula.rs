//! Postfix programs emitted by the lyrics compiler. CSS is untrusted, so check
//! stack depth, arity and instruction count once, before sampling any frames.
use crate::{
    animation::{Expression, Pose},
    song::Line,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameInputs {
    pub time: f32,
    pub rate: f32,
    pub viewport: (f32, f32),
    pub velocity: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    pub frame: FrameInputs,
    pub distance: f32,
    pub line: f32,
    pub word: f32,
    pub part: f32,
    pub cues: [f32; 4],
    // Durations and signed local clocks are in milliseconds.
    pub line_ms: f32,
    pub line_elapsed: f32,
    pub word_ms: f32,
    pub word_elapsed: f32,
    pub part_ms: f32,
    pub part_elapsed: f32,
    pub words: u32,
    pub structure: Structure,
    pub letter: LetterInputs,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Structure {
    pub word: u32,
    pub syllables: u32,
    pub syllable: u32,
    pub word_letters: u32,
    pub syllable_letters: u32,
    pub offset: u32,
    pub letter_ms: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LetterInputs {
    pub grapheme: u32,
    pub position: f32,
    pub start: f32,
    pub duration: f32,
    pub progress: f32,
}

impl Inputs {
    pub fn for_line(line: &Line, lyric: f32, distance: f32, cues: bool, frame: FrameInputs) -> Self {
        let elapsed = lyric - line.start_s;
        let mut inputs = Self {
            frame,
            words: line.groups.len() as u32,
            line_ms: line.duration_s * 1000.,
            line_elapsed: elapsed * 1000.,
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

    pub fn channels(expression: Option<&Expression>, progress: f32) -> [f32; 4] {
        let Some(e) = expression else { return [0.; 4] };
        let [intensity, emphasis, stretch] =
            ["intensity", "emphasis", "stretch"].map(|key| e.value(key, progress).unwrap_or(0.).clamp(0., 1.));
        [intensity, emphasis, stretch, e.value("pitch", progress).unwrap_or(0.).clamp(-24., 24.)]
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
    Time,
    Width,
    Height,
    Rate,
    Velocity,
    Words,
    WordIndex,
    Syllables,
    SyllableIndex,
    WordLetters,
    SyllableLetters,
    LetterDuration,
    WordLetter,
    SyllableLetter,
    LineDuration,
    LineElapsed,
    WordDuration,
    WordElapsed,
    PartDuration,
    PartElapsed,
    Position,
    Start,
    End,
    Duration,
    Elapsed,
    Highlight,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,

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

impl Op {
    fn arity(self) -> usize {
        use Op::*;
        match self {
            Neg | Abs | Sin | Cos => 1,
            Add | Sub | Mul | Div | Min | Max | Lt | Le | Gt | Ge | Eq | Ne => 2,
            _ => 0,
        }
    }

    // Only these operands are fixed until the timed line is laid out again.
    fn fixed(self) -> bool {
        use Op::*;
        self.arity() > 0
            || matches!(
                self,
                Literal(_)
                    | Words
                    | WordIndex
                    | Syllables
                    | SyllableIndex
                    | WordLetters
                    | SyllableLetters
                    | LetterDuration
                    | WordLetter
                    | SyllableLetter
                    | LineDuration
                    | WordDuration
                    | PartDuration
                    | Position
                    | Start
                    | End
                    | Duration
            )
    }
}

/// Split a validated postfix binary expression at its two argument trees.
fn binary(ops: &[Op]) -> Option<(&[Op], Op, &[Op])> {
    let (&op, args) = ops.split_last()?;
    if op.arity() != 2 {
        return None;
    }
    let mut needed = 1;
    for (i, arg) in args.iter().enumerate().rev() {
        needed = needed - 1 + arg.arity();
        if needed == 0 {
            return Some((&args[..i], op, &args[i..]));
        }
    }
    None
}

/// Common keyframe clocks have the form (elapsed - start) / duration.
/// Fold the two independent expressions once per cluster without rearranging
/// any floating-point arithmetic or approximating the keyframe curves.
pub(crate) struct Window<'a> {
    start: Origin<'a>,
    duration: Option<&'a [Op]>,
}

enum Origin<'a> {
    Part,
    Sweep,
    Offset(&'a [Op], bool),
}

impl Window<'_> {
    pub fn highlight(&self) -> bool {
        self.duration.is_none()
    }

    pub fn resolve(&self, inputs: &Inputs) -> Option<(f32, f32)> {
        let delay = match self.start {
            Origin::Part => 0.,
            Origin::Sweep => inputs.letter.start,
            Origin::Offset(code, add) => {
                let v = Program::run(code, inputs)?;
                if add {
                    -v
                } else {
                    v
                }
            }
        };
        let Some(code) = self.duration else {
            return Some((delay, inputs.letter.duration));
        };
        let length = Program::run(code, inputs)?;
        (length != 0.).then_some((delay, length))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Property {
    Scalar,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    property: Property,
    relative: bool,
    ops: Vec<Op>,
    pub uses_cues: bool,
    pub gain_slot: Option<usize>,
}

const STACK: usize = 64;

impl Program {
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > 4096 {
            return None;
        }
        let mut tokens = text.trim().strip_prefix("formula(")?.strip_suffix(')')?.split_whitespace();
        let name = tokens.next()?;
        let relative = name.starts_with('+');
        let name = name.strip_prefix('+').unwrap_or(name);
        let unit = tokens.next()?;
        use Property::*;
        let property = match (name, unit) {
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
                "syllable.progress" | "letter.progress" => Part,
                "time" => Time,
                "viewport.width" => Width,
                "viewport.height" => Height,
                "playback.rate" => Rate,
                "scroll.velocity" => Velocity,
                "line.words" => Words,
                "word.index" => WordIndex,
                "word.syllables" => Syllables,
                "syllable.index" => SyllableIndex,
                "word.letters" => WordLetters,
                "syllable.letters" => SyllableLetters,
                "letter.duration" => LetterDuration,
                "letter.index" => WordLetter,
                "letter.syllable-index" => SyllableLetter,
                "line.duration" => LineDuration,
                "line.elapsed" => LineElapsed,
                "word.duration" => WordDuration,
                "word.elapsed" => WordElapsed,
                "syllable.duration" => PartDuration,
                "syllable.elapsed" => PartElapsed,
                "letter.position" => Position,
                "highlight.start" => Start,
                "highlight.end" => End,
                "highlight.duration" => Duration,
                "highlight.elapsed" => Elapsed,
                "highlight.progress" | "letter.highlight" => Highlight,
                "lt" => Lt,
                "le" => Le,
                "gt" => Gt,
                "ge" => Ge,
                "eq" => Eq,
                "ne" => Ne,
                "expression.pitch" => Cue(3),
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
        (depth == 1).then_some(Self { property, relative, ops, uses_cues, gain_slot: None })
    }

    pub fn timeline(&self) -> bool {
        self.property == Property::Timeline
    }
    pub fn condition(&self) -> bool {
        self.property == Property::Condition
    }

    pub fn reflows(&self) -> bool {
        matches!(self.property, Property::Advance | Property::Spacing(_))
    }
    pub fn animates_weight(&self) -> bool {
        self.property == Property::Weight
    }

    pub fn gain(&self) -> bool {
        self.property == Property::Gain
    }
    pub fn can_raise(&self) -> bool {
        self.ops.iter().any(|op| op.arity() == 0 && !matches!(op, Op::Literal(_)))
            || self.eval(&Inputs::default()).is_some_and(|v| v > 1.)
    }

    pub fn fixed(&self) -> bool {
        self.ops.iter().all(|op| op.fixed())
    }

    pub(crate) fn window(&self) -> Option<Window<'_>> {
        use Op::*;
        if self.ops == [Highlight] {
            return Some(Window { start: Origin::Sweep, duration: None });
        }
        let (numerator, Div, duration) = binary(&self.ops)? else {
            return None;
        };
        if !duration.iter().all(|op| op.fixed()) {
            return None;
        }
        let start = match numerator {
            [PartElapsed] => Origin::Part,
            [Elapsed] => Origin::Sweep,
            _ => {
                let ([PartElapsed], op @ (Sub | Add), rest) = binary(numerator)? else {
                    return None;
                };
                if !rest.iter().all(|op| op.fixed()) {
                    return None;
                }
                Origin::Offset(rest, op == Add)
            }
        };
        Some(Window { start, duration: Some(duration) })
    }

    fn run(ops: &[Op], inputs: &Inputs) -> Option<f32> {
        use Op::*;
        let mut stack = [0_f32; STACK];
        let mut n = 0;
        for &op in ops {
            let value = match op {
                Literal(x) => x,
                Distance => inputs.distance,
                Line => inputs.line,
                Word => inputs.word,
                Part => inputs.part,
                Cue(i) => inputs.cues[i],
                Time => inputs.frame.time,
                Width => inputs.frame.viewport.0,
                Height => inputs.frame.viewport.1,
                Rate => inputs.frame.rate,
                Velocity => inputs.frame.velocity,
                Words => inputs.words as f32,
                WordIndex => inputs.structure.word as f32,
                Syllables => inputs.structure.syllables as f32,
                SyllableIndex => inputs.structure.syllable as f32,
                WordLetters => inputs.structure.word_letters as f32,
                SyllableLetters => inputs.structure.syllable_letters as f32,
                LetterDuration => inputs.structure.letter_ms,
                WordLetter => (inputs.structure.offset + inputs.letter.grapheme) as f32,
                SyllableLetter => inputs.letter.grapheme as f32,
                LineDuration => inputs.line_ms,
                LineElapsed => inputs.line_elapsed,
                WordDuration => inputs.word_ms,
                WordElapsed => inputs.word_elapsed,
                PartDuration => inputs.part_ms,
                PartElapsed => inputs.part_elapsed,
                Position => inputs.letter.position,
                Start => inputs.letter.start,
                End => inputs.letter.start + inputs.letter.duration,
                Duration => inputs.letter.duration,
                Elapsed => inputs.part_elapsed - inputs.letter.start,
                Highlight => inputs.letter.progress,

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
                        Lt => u8::from(a < b) as f32,
                        Le => u8::from(a <= b) as f32,
                        Gt => u8::from(a > b) as f32,
                        Ge => u8::from(a >= b) as f32,
                        Eq => u8::from(a == b) as f32,
                        Ne => u8::from(a != b) as f32,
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
        Some(stack[0])
    }

    pub fn eval(&self, inputs: &Inputs) -> Option<f32> {
        let value = Self::run(&self.ops, inputs)?;
        if value.abs() > 1e6 {
            return None;
        }
        use Property::*;
        Some(match self.property {
            Timeline => value.clamp(0., 1.),
            Condition | Scalar | Advance | Spacing(_) => value,
            Weight | Blur | GlowRadius if self.relative => value,
            Weight => value.clamp(1., 1000.),
            Opacity => value.clamp(0., 1.),
            Gain => value.clamp(1., 4.),
            Glow => value.clamp(0., 4.),
            Blur | GlowRadius => value.clamp(0., 128.),
            Sepia => value.clamp(0., 1.),
            Hue => value % 360.,
            Saturate | Brightness => value.clamp(0., 100.),
            Scale | ScaleX | ScaleY => value.clamp(-100., 100.),
            X(_) | Y(_) => value,
        })
    }

    #[cfg(test)]
    pub fn pose(&self, inputs: &Inputs) -> Pose {
        let Some(v) = self.eval(inputs) else { return Pose::REST };
        self.with_value(v)
    }
    pub(crate) fn neutral(&self, weight: f32) -> f32 {
        use Property::*;
        match self.property {
            Scale | ScaleX | ScaleY | Opacity | Gain | Glow | Brightness | Saturate => 1.,
            Weight if !self.relative => weight,
            _ => 0.,
        }
    }
    pub(crate) fn with_value(&self, v: f32) -> Pose {
        let mut p = Pose::REST;
        use Property::*;
        match self.property {
            Weight if self.relative => p.weight_delta = v,
            Weight => p.weight = Some(v),
            Advance => p.width = v,
            Spacing(em) => p.spacing[em as usize] = v,
            Blur => p.blur = v,
            Brightness => p.brightness = v,
            Saturate => p.saturation = v,
            Hue => p.hue = v,
            GlowRadius if self.relative => p.radius_delta = v,
            Opacity => p.alpha = v,
            Gain => p.gain = v,
            Glow => p.glow = v,
            GlowRadius => p.glow_radius = Some(v),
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
                inputs: Inputs { line, cues: [intensity, 0., 0., 0.], ..Default::default() },
            })
        };
        assert_eq!(at(1.5, 0.5, 0.8), Some(460.));
        assert_eq!(at(-1.5, 0., 0.8), Some(380.));
        assert_eq!(at(5., 0., 0.), Some(190.));
        assert_eq!(at(1.5, 0.5, 0.8), Some(460.));
    }

    #[test]
    fn logical_order_visual_position_and_highlight_are_independent() {
        let inputs = Inputs {
            part: 0.2,
            part_elapsed: 120.,
            structure: Structure { offset: 3, word_letters: 7, syllable_letters: 4, ..Default::default() },
            letter: LetterInputs { grapheme: 0, position: 1., start: 100., duration: 80., progress: 0.25 },
            cues: [0., 0., 0., -3.],
            ..Default::default()
        };
        for (code, expected) in [
            ("letter.syllable-index syllable.letters div", 0.),
            ("letter.position", 1.),
            ("letter.index", 3.),
            ("word.letters", 7.),
            ("letter.progress", 0.2),
            ("highlight.end", 180.),
            ("highlight.elapsed", 20.),
            ("highlight.progress", 0.25),
            ("letter.highlight", 0.25),
            ("expression.pitch", -3.),
        ] {
            let program = Program::parse(&format!("formula(translate-y px {code})")).unwrap();
            assert_eq!(program.eval(&inputs), Some(expected), "{code}");
        }
    }

    #[test]
    fn frame_inputs_mix_with_word_timing_and_set_a_radius() {
        let inputs = Inputs {
            frame: FrameInputs { time: 3., rate: 2., viewport: (600., 300.), velocity: -50. },
            word_ms: 500.,
            ..Default::default()
        };
        let p = Program::parse("formula(glow-radius px time playback.rate mul viewport.width viewport.height div add scroll.velocity abs add word.duration 1000 div mul)").unwrap();
        assert_eq!(p.pose(&inputs).glow_radius, Some(29.));
    }

    #[test]
    fn malformed_or_undefined_programs_cannot_poison_a_pose() {
        for code in
            ["add", "0 neg mul", "1 2", "NaN", "unknown", &"1 ".repeat(65), &format!("1 {}", "neg ".repeat(128))]
        {
            assert!(Program::parse(&format!("formula(scale number {code})")).is_none());
        }
        let p = Program::parse("formula(scale number line.progress word.progress div)").unwrap();
        assert_eq!(p.pose(&Inputs::default()).motion, Pose::REST.motion);
        assert_eq!(p.pose(&Inputs { line: 0.75, word: 0.5, ..Default::default() }).motion.sx, 1.5);
    }
}
