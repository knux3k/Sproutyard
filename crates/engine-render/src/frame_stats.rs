//! Frame pacing numbers of a windowed run (decision 0173). Fixed-size histograms, so a run of
//! any length uses the same memory (MEMORY-AND-CRASHES.md: every log bounded).

use serde_json::{Value, json};

/// Bucket width of [`Histogram`] in milliseconds.
pub const BUCKET_MS: f64 = 0.05;
/// Buckets; times at or above `BUCKETS * BUCKET_MS` (200 ms) land in the last one.
pub const BUCKETS: usize = 4000;

/// Times in milliseconds, 0.05 ms resolution up to 200 ms, exact count, mean and max.
#[derive(Clone)]
pub struct Histogram {
    counts: Box<[u32; BUCKETS]>,
    count: u64,
    sum: f64,
    max: f64,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            counts: Box::new([0; BUCKETS]),
            count: 0,
            sum: 0.0,
            max: 0.0,
        }
    }
}

impl Histogram {
    pub fn add(&mut self, ms: f64) {
        let ms = ms.max(0.0);
        let i = ((ms / BUCKET_MS) as usize).min(BUCKETS - 1);
        self.counts[i] = self.counts[i].saturating_add(1);
        self.count += 1;
        self.sum += ms;
        self.max = self.max.max(ms);
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    /// The upper edge of the bucket holding fraction `q` (0..1) of the samples; 0 when empty.
    pub fn quantile(&self, q: f64) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        let want = ((q * self.count as f64).ceil() as u64).max(1);
        let mut seen = 0u64;
        for (i, c) in self.counts.iter().enumerate() {
            seen += u64::from(*c);
            if seen >= want {
                return ((i + 1) as f64 * BUCKET_MS).min(self.max);
            }
        }
        self.max
    }

    /// How many samples are above `ms`.
    pub fn above(&self, ms: f64) -> u64 {
        let from = ((ms / BUCKET_MS).ceil() as usize).min(BUCKETS);
        self.counts[from..].iter().map(|c| u64::from(*c)).sum()
    }

    /// `{count, mean, p50, p95, p99, max}` in milliseconds, rounded to 0.01.
    pub fn summary(&self) -> Value {
        let r = |x: f64| (x * 100.0).round() / 100.0;
        let mean = if self.count == 0 {
            0.0
        } else {
            self.sum / self.count as f64
        };
        json!({
            "count": self.count,
            "mean_ms": r(mean),
            "p50_ms": r(self.quantile(0.50)),
            "p95_ms": r(self.quantile(0.95)),
            "p99_ms": r(self.quantile(0.99)),
            "max_ms": r(self.max),
        })
    }
}

/// Everything a windowed run measures about its frames.
#[derive(Clone, Default)]
pub struct FrameStats {
    /// Wall time between consecutive presents.
    pub interval: Histogram,
    /// Main-thread work of a frame: simulation ticks, extraction, encoding, submit, present.
    pub cpu: Histogram,
    /// From the OS input event reaching the window to the present call of the first frame
    /// that simulated it. The display adds its queue (about `frame_latency` refreshes with
    /// vsync) on top; that part cannot be seen from inside the process.
    pub input_latency: Histogram,
    /// Frames that ran 0, 1, 2 and 3 or more simulation ticks. With a display refresh equal
    /// to the tick rate, anything outside the "1" column is visible judder.
    pub ticks_per_frame: [u64; 4],
    /// Frames the surface skipped (timeout, occluded, outdated).
    pub skipped: u64,
    pub resizes: u64,
    pub focus_losses: u64,
    /// Times the OS took the window's surface away and gave it back (an Android app sent to
    /// the background and brought back; decision 0592). The simulation went on from where
    /// it stopped each time.
    pub suspends: u64,
    /// Display refresh rate the OS reports for the window's monitor, if any.
    pub refresh_hz: Option<f64>,
    /// Present mode actually in use (after falling back from the requested one).
    pub present_mode: String,
    pub frame_latency: u32,
    pub size: (u32, u32),
    pub fullscreen: bool,
    /// Main-thread time of the warm-up frames (`window::WARMUP_FRAMES`), not in the histograms.
    pub warmup_ms: f64,
    /// Pipelines the renderer made after its first frame (decision 0412): each one stopped a
    /// frame for a driver compile. Counted since the last GPU device was opened.
    pub late_pipelines: u32,
    /// Fonts loaded and glyph blocks baked after the first frame that `UiFontsReady` did not
    /// ask for ahead (decision 0713).
    pub late_fonts: u32,
    /// Frames shown more than one and a half target frame times after the frame before
    /// (decision 0421), warm-up frames left out. The target is `late_target_ms`.
    pub late_frames: u64,
    /// The frame time late frames are judged against: the frame cap's when one paces the
    /// run, else the display's refresh time with vsync. `None`: nothing paces the run and no
    /// frame is counted late.
    pub late_target_ms: Option<f64>,
    /// The automatic render scale, when the player turned it on (decision 0421).
    pub auto_scale: Option<crate::frame_pacing::AutoScaleStats>,
}

impl FrameStats {
    pub fn ticks(&mut self, n: u32) {
        self.ticks_per_frame[(n as usize).min(3)] += 1;
    }

    /// The numbers as JSON, for the `run` output and `--frame-stats` files.
    pub fn summary(&self) -> Value {
        let frames = self.cpu.count();
        let budget = self.refresh_hz.map(|hz| 1000.0 / hz);
        json!({
            "frames": frames,
            "warmup_ms": (self.warmup_ms * 100.0).round() / 100.0,
            "late_pipelines": self.late_pipelines,
            "late_fonts": self.late_fonts,
            "present_mode": self.present_mode,
            "frame_latency": self.frame_latency,
            "refresh_hz": self.refresh_hz,
            "size": [self.size.0, self.size.1],
            "fullscreen": self.fullscreen,
            "interval": self.interval.summary(),
            "cpu": self.cpu.summary(),
            "input_latency": self.input_latency.summary(),
            // Presents that took longer than 1.5 refreshes: a refresh was shown twice.
            "missed_refreshes": budget.map(|b| self.interval.above(b * 1.5)),
            // Frames shown more than 1.5 target frame times after the one before.
            "late_frames": self.late_frames,
            "late_target_ms": self.late_target_ms.map(|t| (t * 100.0).round() / 100.0),
            "auto_scale": self.auto_scale.map(|a| {
                let r = |x: f32| (f64::from(x) * 100.0).round() / 100.0;
                json!({
                    "min": r(a.min),
                    "max": r(a.max),
                    "target_ms": (a.target_ms * 100.0).round() / 100.0,
                    "scale": r(a.scale),
                    "lowest": r(a.lowest),
                    "steps": a.steps,
                })
            }),
            "ticks_per_frame": {
                "0": self.ticks_per_frame[0],
                "1": self.ticks_per_frame[1],
                "2": self.ticks_per_frame[2],
                "3+": self.ticks_per_frame[3],
            },
            "skipped": self.skipped,
            "resizes": self.resizes,
            "focus_losses": self.focus_losses,
            "suspends": self.suspends,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_come_from_bucket_edges() {
        let mut h = Histogram::default();
        for i in 0..100 {
            h.add(16.0 + f64::from(i) * 0.01); // 16.00 .. 16.99
        }
        assert_eq!(h.count(), 100);
        assert!((h.quantile(0.5) - 16.5).abs() < 0.06, "{}", h.quantile(0.5));
        assert!(h.quantile(0.99) <= 16.99 + 1e-9);
        assert_eq!(h.above(17.0), 0);
        h.add(500.0);
        assert_eq!(h.above(17.0), 1);
        assert_eq!(h.summary()["max_ms"], 500.0);
    }

    #[test]
    fn empty_stats_summarize_to_zeros() {
        let s = FrameStats::default();
        let v = s.summary();
        assert_eq!(v["interval"]["p99_ms"], 0.0);
        assert_eq!(v["missed_refreshes"], Value::Null);
    }
}
