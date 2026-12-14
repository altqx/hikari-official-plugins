use std::collections::VecDeque;

pub const BINS: usize = 32;
pub const HISTORY: usize = 12;
pub const DEFAULT_SENSITIVITY: i32 = 50;
pub const DEFAULT_MIN_GAP: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    pub difference: f64,
    pub histogram: f64,
    pub contrast: f64,
}

pub fn thresholds(sensitivity: i32) -> Thresholds {
    let scale = 2.0_f64.powf(f64::from(50 - sensitivity) / 25.0);
    Thresholds {
        difference: 0.12 * scale,
        histogram: 0.35 * scale,
        contrast: 2.2,
    }
}

fn histogram(pixels: &[u8]) -> [u32; BINS] {
    let mut bins = [0u32; BINS];
    for &p in pixels {
        bins[(p >> 3) as usize] += 1;
    }
    bins
}

fn mean(values: &VecDeque<f64>) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

pub fn measure(
    previous: &[u8],
    pixels: &[u8],
    previous_histogram: &[u32; BINS],
    bins: &[u32; BINS],
) -> (f64, f64) {
    let count = pixels.len().min(previous.len());
    if count == 0 {
        return (0.0, 0.0);
    }
    let difference: u64 = previous[..count]
        .iter()
        .zip(&pixels[..count])
        .map(|(&a, &b)| u64::from(a.abs_diff(b)))
        .sum();
    let spread: u64 = previous_histogram
        .iter()
        .zip(bins)
        .map(|(&a, &b)| u64::from(a.abs_diff(b)))
        .sum();
    (
        difference as f64 / (count as f64 * 255.0),
        spread as f64 / (2.0 * count as f64),
    )
}

pub struct Detector {
    sensitivity: i32,
    limits: Thresholds,
    min_gap: usize,
    previous: Option<Vec<u8>>,
    previous_histogram: Option<[u32; BINS]>,
    history: VecDeque<f64>,
    last: Option<usize>,
    keyframes: Vec<usize>,
}

impl Detector {
    pub fn new(sensitivity: i32, min_gap: usize) -> Self {
        Self {
            sensitivity,
            limits: thresholds(sensitivity),
            min_gap,
            previous: None,
            previous_histogram: None,
            history: VecDeque::with_capacity(HISTORY + 1),
            last: None,
            keyframes: Vec::new(),
        }
    }

    pub fn sensitivity(&self) -> i32 {
        self.sensitivity
    }

    pub fn min_gap(&self) -> usize {
        self.min_gap
    }

    pub fn keyframes(&self) -> &[usize] {
        &self.keyframes
    }

    pub fn into_keyframes(self) -> Vec<usize> {
        self.keyframes
    }

    pub fn push(&mut self, frame: usize, pixels: Vec<u8>) -> bool {
        let bins = histogram(&pixels);
        let cut = match (&self.previous, &self.previous_histogram) {
            (None, _) | (_, None) => true,
            (Some(prev), Some(prev_hist)) => {
                let (difference, spread) = measure(prev, &pixels, prev_hist, &bins);
                let score = difference + spread / 4.0;
                let usual = mean(&self.history);
                let stands_out = self.history.is_empty() || score >= self.limits.contrast * usual;
                let mut is_cut = (difference >= self.limits.difference
                    || spread >= self.limits.histogram)
                    && stands_out;
                if is_cut
                    && let Some(last) = self.last
                    && frame.saturating_sub(last) < self.min_gap
                {
                    is_cut = false;
                }
                self.history.push_back(score);
                if self.history.len() > HISTORY {
                    self.history.pop_front();
                }
                is_cut
            }
        };

        if cut {
            self.last = Some(frame);
            self.keyframes.push(frame);
        }
        self.previous = Some(pixels);
        self.previous_histogram = Some(bins);
        cut
    }
}
