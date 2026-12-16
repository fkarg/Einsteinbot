//! Per-worker calibration for ordinary exact shots. The two loops sum the same
//! forces in server order. Dispatch outside the substep loop so each version
//! stays specialized, and keep the original loop on short or noisy evidence.
use std::cell::Cell;
use std::time::{Duration, Instant};

const SAMPLES: u8 = 16;

#[derive(Clone, Copy, Default)]
struct Trial {
    skip: u8,
    samples: u8,
    wins: u8,
}

impl Trial {
    fn record(&mut self, single: Duration, paired: Duration) {
        // Require a repeatable advantage beyond a few percent of timing noise.
        self.wins +=
            u8::from(!paired.is_zero() && paired.as_nanos() * 100 < single.as_nanos() * 97);
        self.samples += 1;
        self.skip = 127;
    }
}

thread_local! {
    static TRIAL: Cell<Trial> = Cell::default();
}

pub(super) fn select<T: PartialEq>(single: impl FnOnce() -> T, paired: impl FnOnce() -> T) -> T {
    let mut trial = TRIAL.get();
    if trial.samples == SAMPLES {
        return if trial.wins >= 12 { paired() } else { single() };
    }
    if trial.skip > 0 {
        trial.skip -= 1;
        TRIAL.set(trial);
        return single();
    }

    fn measure<T>(run: impl FnOnce() -> T) -> (T, Duration) {
        let start = Instant::now();
        let value = run();
        (value, start.elapsed())
    }

    // Alternate order on identical inputs. Always return the original result
    // during calibration and permanently fall back on any disagreement.
    let ((base, a), (other, b)) = if trial.samples % 2 == 0 {
        (measure(single), measure(paired))
    } else {
        let second = measure(paired);
        (measure(single), second)
    };
    if base == other {
        trial.record(a, b);
    } else {
        trial.samples = SAMPLES;
        trial.wins = 0;
    }
    TRIAL.set(trial);
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_runs_once_and_returns_the_original_result() {
        TRIAL.set(Trial::default());
        let mut singles = 0;
        let mut pairs = 0;
        for _ in 0..=15 * 128 {
            select(|| singles += 1, || pairs += 1);
        }
        assert_eq!((singles, pairs), (1921, 16));
        assert_eq!(TRIAL.get().samples, SAMPLES);
        let paired = TRIAL.get().wins >= 12;
        for _ in 0..256 {
            select(|| singles += 1, || pairs += 1);
        }
        assert_eq!(
            (singles, pairs),
            if paired { (1921, 272) } else { (2177, 16) }
        );
    }

    #[test]
    fn only_a_consistent_gain_locks_in_paired_gravity() {
        for (wins, expected) in [(0, false), (11, false), (12, true), (16, true)] {
            let mut trial = Trial::default();
            for i in 0..SAMPLES {
                let elapsed = if i < wins { 96 } else { 97 };
                trial.record(Duration::from_micros(100), Duration::from_micros(elapsed));
            }
            TRIAL.set(trial);
            for _ in 0..256 {
                assert_eq!(select(|| false, || true), expected);
            }
        }
    }

    #[test]
    fn disagreement_permanently_keeps_the_original() {
        TRIAL.set(Trial {
            samples: 15,
            wins: 15,
            skip: 0,
        });
        assert_eq!(select(|| 1, || 2), 1);
        for _ in 0..256 {
            assert_eq!(select(|| 1, || panic!("retried a mismatching loop")), 1);
        }
    }
}
