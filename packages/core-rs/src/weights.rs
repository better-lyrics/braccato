//! A staged font keeps adjacent triples of weights in RGB, in vertical
//! strips of the same slot. Sharing the endpoint between strips lets every
//! interpolation read one texel on both graphics backends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stages {
    Sampled(u8),
    Exact,
}

impl Stages {
    pub fn parse(value: &str) -> Self {
        match value {
            "exact" | "none" | "0" => Self::Exact,
            _ => Self::Sampled(value.parse().ok().filter(|n| (3..=17).contains(n)).unwrap_or(3)),
        }
    }

    pub fn strips(self) -> usize {
        match self {
            Self::Exact => 1,
            Self::Sampled(n) => n as usize / 2,
        }
    }

    // Include the resting face even when it isn't the midpoint of the range.
    fn grid(self, base: f32) -> (f32, f32) {
        let Self::Sampled(n) = self else { unreachable!() };
        let last = (n - 1) as f32;
        let pivot = if base <= 100. {
            0.
        } else if base >= 900. {
            last
        } else {
            ((base - 100.) * last / 800.).round().clamp(1., last - 1.)
        };
        (last, pivot)
    }

    /// Red stores the middle weight, green the higher and blue the lower.
    pub fn triple(self, base: f32, strip: usize) -> [f32; 3] {
        if self == Self::Sampled(3) && base > 100. && base < 900. {
            return [base, 900., 100.];
        }
        let (last, pivot) = self.grid(base);
        let weight = |index: usize| {
            let i = (index as f32).min(last);
            if i == pivot {
                base
            } else if i < pivot {
                100. + (base - 100.) * (i / pivot)
            } else {
                base + (900. - base) * ((i - pivot) / (last - pivot))
            }
        };
        let start = 2 * strip;
        [weight(start + 1), weight(start + 2), weight(start)]
    }

    /// The strip and signed blend from its middle to one neighbour.
    pub fn select(self, base: f32, target: f32) -> (usize, f32) {
        if self == Self::Exact {
            return (0, 0.);
        }
        let mix = if target == base {
            0.
        } else if target > base {
            (target - base) / (900. - base)
        } else {
            (target - base) / (base - 100.)
        };
        if self == Self::Sampled(3) && base > 100. && base < 900. {
            return (0, mix);
        }
        let (last, pivot) = self.grid(base);
        let at = pivot + mix * if mix > 0. { last - pivot } else { pivot };
        let strip = (at as usize / 2).min(self.strips() - 1);
        (strip, at - (strip * 2 + 1) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_cover_the_range_and_include_the_resting_face() {
        for n in 3..=17 {
            let grid = Stages::Sampled(n);
            for base in [100., 100.5, 325., 500., 700., 899.5, 900.] {
                for target in (100..=900).map(|w| w as f32) {
                    let (strip, mix) = grid.select(base, target);
                    let [rest, high, low] = grid.triple(base, strip);
                    let other = if mix > 0. { high } else { low };
                    let result = rest + mix.abs() * (other - rest);
                    assert!((result - target).abs() < 0.001);
                    assert!(mix.abs() <= 1.);
                    if target == base {
                        assert!(mix.fract() == 0.);
                    }
                }
            }
        }
    }

    #[test]
    fn stage_count_is_bounded_and_exact_disables_blending() {
        assert_eq!(Stages::parse("17").strips(), 8);
        for input in ["", "2", "18", "255", "-1", "3.2"] {
            assert_eq!(Stages::parse(input), Stages::Sampled(3));
        }
        assert_eq!(Stages::parse("exact").select(400., 715.), (0, 0.));
    }
}
