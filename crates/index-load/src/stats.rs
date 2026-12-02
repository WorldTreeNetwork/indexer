//! Open-loop samples. Latency is completion minus scheduled time.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    RetryLater,
    Err,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub scheduled_us: u64,
    pub send_us: u64,
    pub done_us: u64,
    pub outcome: Outcome,
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub n: u64,
    pub ok: u64,
    pub errors: u64,
    pub retry_later: u64,
    pub retry_later_excused: u64,
    pub rps: f64,
    pub p50_us: u64,
    pub p99_us: u64,
    pub queue_p50_us: u64,
    pub span_us: u64,
}

/// `window` excuses `retry later` whose scheduled time falls inside it.
pub fn summarize(samples: &[Sample], window: Option<(u64, u64)>) -> Summary {
    let mut latency = Vec::with_capacity(samples.len());
    let mut queue = Vec::with_capacity(samples.len());
    let mut ok = 0u64;
    let mut errors = 0u64;
    let mut retry = 0u64;
    let mut excused = 0u64;
    let mut end = 0u64;
    for s in samples {
        latency.push(s.done_us.saturating_sub(s.scheduled_us));
        queue.push(s.send_us.saturating_sub(s.scheduled_us));
        end = end.max(s.done_us);
        match s.outcome {
            Outcome::Ok => ok += 1,
            Outcome::RetryLater => {
                retry += 1;
                let inside =
                    window.is_some_and(|(a, b)| s.scheduled_us >= a && s.scheduled_us <= b);
                if inside {
                    excused += 1;
                } else {
                    errors += 1;
                }
            }
            Outcome::Err => errors += 1,
        }
    }
    latency.sort_unstable();
    queue.sort_unstable();
    let span_us = end;
    let rps = if span_us == 0 {
        0.0
    } else {
        ok as f64 * 1_000_000.0 / span_us as f64
    };
    Summary {
        n: samples.len() as u64,
        ok,
        errors,
        retry_later: retry,
        retry_later_excused: excused,
        rps,
        p50_us: percentile(&latency, 50, 100),
        p99_us: percentile(&latency, 99, 100),
        queue_p50_us: percentile(&queue, 50, 100),
        span_us,
    }
}

/// Nearest rank: `ceil(n * num / den) - 1` on a sorted slice.
pub fn percentile(sorted: &[u64], num: u64, den: u64) -> u64 {
    if sorted.is_empty() || den == 0 {
        return u64::MAX;
    }
    let n = sorted.len() as u64;
    let rank = n.saturating_mul(num).saturating_add(den - 1) / den;
    let idx = rank.saturating_sub(1) as usize;
    sorted[idx.min(sorted.len() - 1)]
}

pub fn meets(summary: &Summary, pass_rps: u64, pass_p99_us: u64) -> bool {
    if summary.n == 0 || summary.errors != 0 || summary.p99_us > pass_p99_us {
        return false;
    }
    // Successes / span >= pass_rps, in integer arithmetic.
    (summary.ok as u128).saturating_mul(1_000_000) >= (pass_rps as u128) * (summary.span_us as u128)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_is_nearest_rank() {
        let s: Vec<u64> = (1..=100).collect();
        assert_eq!(percentile(&s, 50, 100), 50);
        assert_eq!(percentile(&s, 99, 100), 99);
        assert_eq!(percentile(&[7], 99, 100), 7);
        assert_eq!(percentile(&[], 99, 100), u64::MAX);
        let sixty: Vec<u64> = (0..60).collect();
        assert_eq!(percentile(&sixty, 99, 100), 59);
    }

    #[test]
    fn retry_later_is_excused_only_inside_the_window() {
        let samples = [
            Sample {
                scheduled_us: 10,
                send_us: 10,
                done_us: 20,
                outcome: Outcome::RetryLater,
            },
            Sample {
                scheduled_us: 100,
                send_us: 100,
                done_us: 110,
                outcome: Outcome::RetryLater,
            },
            Sample {
                scheduled_us: 0,
                send_us: 0,
                done_us: 1_000_000,
                outcome: Outcome::Ok,
            },
        ];
        let sum = summarize(&samples, Some((0, 50)));
        assert_eq!(sum.retry_later, 2);
        assert_eq!(sum.retry_later_excused, 1);
        assert_eq!(sum.errors, 1);
        assert_eq!(sum.ok, 1);
    }
}
