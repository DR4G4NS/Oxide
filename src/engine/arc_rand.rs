//! Arc `arc.math.Rand` xorshift128+ (audit LOW: seeded sequences).

#[derive(Clone, Debug)]
pub struct ArcRand {
    seed0: u64,
    seed1: u64,
}

impl ArcRand {
    pub fn new(seed: i64) -> Self {
        let mut rand = Self { seed0: 0, seed1: 0 };
        rand.set_seed(seed);
        rand
    }

    /// Arc initializes the two words by applying the MurmurHash3 64-bit
    /// finalizer twice. Zero is mapped to the signed long minimum first.
    pub fn set_seed(&mut self, seed: i64) {
        fn mix(value: u64) -> u64 {
            let value = (value ^ (value >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
            let value = (value ^ (value >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
            value ^ (value >> 33)
        }
        self.seed0 = mix(if seed == 0 { i64::MIN } else { seed } as u64);
        self.seed1 = mix(self.seed0);
    }

    /// `Rand.nextLong` xorshift128+.
    pub fn next_long(&mut self) -> i64 {
        let mut s1 = self.seed0;
        let s0 = self.seed1;
        self.seed0 = s0;
        s1 ^= s1 << 23;
        self.seed1 = s1 ^ s0 ^ (s1 >> 17) ^ (s0 >> 26);
        (self.seed1.wrapping_add(s0)) as i64
    }

    pub fn next_float(&mut self) -> f32 {
        ((self.next_long() as u64 >> 40) as f32) * (1.0 / ((1u64 << 24) as f32))
    }

    /// Mathf.chance short-circuits a certain event. chanceDelta
    /// always draws once and multiplies the probability in double precision.
    pub(crate) fn chance(&mut self, probability: f64) -> bool {
        probability >= 1. || f64::from(self.next_float()) < probability
    }

    /// The caller computes both effect coordinates before the headless
    /// renderer discards the visual. These draws can move the next shot.
    pub(crate) fn effect_position(&mut self) {
        self.next_float();
        self.next_float();
    }

    pub(crate) fn effect_delta(&mut self, probability: f64, delta: f32) {
        if f64::from(self.next_float()) < probability * f64::from(delta) {
            self.effect_position();
        }
    }

    pub fn next_double(&mut self) -> f64 {
        (self.next_long() as u64 >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// Uniform integer in [0, bound). Reject the short final interval.
    pub fn below(&mut self, bound: u32) -> u32 {
        assert!(bound > 0);
        let size = u64::from(bound);
        let end = (1u64 << 63) / size * size;
        loop {
            let sample = self.next_long() as u64 >> 1;
            if sample < end {
                return (sample % size) as u32;
            }
        }
    }

    /// Seq.random uses Rand.random(0, size - 1). A singleton never
    /// advances the random stream, unlike a direct nextInt(1) call.
    pub(crate) fn sequence_index(&mut self, size: usize) -> usize {
        if size <= 1 {
            0
        } else {
            self.below(size as u32) as usize
        }
    }

    pub fn range(&mut self, magnitude: f32) -> f32 {
        self.next_float() * magnitude * 2.0 - magnitude
    }

    /// World-stream seeds are raw state, not initial seed values.
    pub fn from_state(seed0: u64, seed1: u64) -> Self {
        Self { seed0, seed1 }
    }

    pub fn state(&self) -> (u64, u64) {
        (self.seed0, self.seed1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_sequence_is_deterministic() {
        let mut a = ArcRand::new(123);
        let mut b = ArcRand::new(123);
        assert_eq!(a.next_long(), b.next_long());
        assert_eq!(a.next_float(), b.next_float());
        let mut c = ArcRand::new(124);
        assert_ne!(ArcRand::new(123).next_long(), c.next_long());
    }

    #[test]
    fn arc_gameplay_random_streams_match_signed_seeds_and_resume() {
        use crate::network::codec::Writes;
        let mut data = vec![];
        for seed in [
            0,
            1,
            -1,
            i64::MIN,
            i64::MAX,
            42,
            7109,
            0x2171_d912_37a7_052a,
        ] {
            let mut rand = ArcRand::new(seed);
            data.write_l(seed).unwrap();
            for n in 1..=256 {
                let (a, b) = rand.state();
                let mut resumed = ArcRand::from_state(a, b);
                let next = rand.next_long();
                assert_eq!(next, resumed.next_long());
                data.write_l(next).unwrap();
                data.write_f(rand.next_float()).unwrap();
                data.write_d(rand.next_double()).unwrap();
                data.write_i(rand.below(n) as i32).unwrap();
                data.write_f(rand.range(12.5)).unwrap();

                // Exercise the narrow interval between a float sample
                // and a double sample, and the certain-event fast path.
                let threshold = match n % 4 {
                    0 => 1.,
                    1 => 0.06 * 0.35,
                    2 => f64::from(rand.clone().next_float()) + 1e-11,
                    _ => 0.,
                };
                data.write_d(threshold).unwrap();
                data.write_bool(rand.chance(threshold)).unwrap();
                data.write_l(rand.clone().next_long()).unwrap();
            }
        }
        if let Some(dir) = std::env::var_os("OXIDE_TERRAIN_FIXTURES") {
            std::fs::write(std::path::Path::new(&dir).join("game-rand.bin"), data).unwrap();
        }
    }
}
