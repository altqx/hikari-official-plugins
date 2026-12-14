use hikari_plugin_api::{Value, json};

use crate::base64;
use crate::detect::{DEFAULT_MIN_GAP, DEFAULT_SENSITIVITY, Detector};

const BATCH: usize = 256;
const EDGE: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub frames: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanOptions {
    pub sensitivity: i32,
    pub min_gap: usize,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            sensitivity: DEFAULT_SENSITIVITY,
            min_gap: DEFAULT_MIN_GAP,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoundResult {
    pub video: VideoInfo,
    pub frames: usize,
    pub keyframes: Vec<usize>,
    pub duration: Option<f64>,
    pub sensitivity: i32,
    pub min_gap: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScanResult {
    Found(FoundResult),
    Cancelled { at: usize, frames: usize },
    NoVideo,
    Failed { message: String },
}

pub trait Job {
    fn progress(&mut self, fraction: Option<f64>, text: &str);
    fn cancelled(&mut self) -> bool;
}

pub trait ScanContext {
    fn call(&mut self, operation: &str, params: Value) -> Result<Value, String>;
    fn progress(&mut self, fraction: Option<f64>, text: &str);
    fn cancelled(&mut self) -> bool;
}

struct SplitContext<'a> {
    call: &'a mut dyn FnMut(&str, Value) -> Result<Value, String>,
    job: &'a mut dyn Job,
}

impl ScanContext for SplitContext<'_> {
    fn call(&mut self, operation: &str, params: Value) -> Result<Value, String> {
        (self.call)(operation, params)
    }

    fn progress(&mut self, fraction: Option<f64>, text: &str) {
        self.job.progress(fraction, text);
    }

    fn cancelled(&mut self) -> bool {
        self.job.cancelled()
    }
}

fn exists(call: &mut dyn FnMut(&str, Value) -> Result<Value, String>, frame: usize) -> bool {
    call(
        "video.frames",
        json!({ "from": frame, "to": frame, "maxEdge": 16 }),
    )
    .is_ok()
}

pub fn frame_count(call: &mut dyn FnMut(&str, Value) -> Result<Value, String>) -> usize {
    if !exists(call, 0) {
        return 0;
    }
    let mut low = 0usize;
    let mut high = 1usize;
    while exists(call, high) {
        low = high;
        high = match high.checked_mul(2) {
            Some(next) => next,
            None => break,
        };
    }
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if exists(call, mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    low + 1
}

pub fn video(call: &mut dyn FnMut(&str, Value) -> Result<Value, String>) -> Option<(u32, u32)> {
    let info = call("video.info", json!({})).ok()?;
    if !info.get("open").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    let width = info.get("width").and_then(Value::as_u64)? as u32;
    let height = info.get("height").and_then(Value::as_u64)? as u32;
    Some((width, height))
}

pub fn same_video(
    call: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
    scanned: &VideoInfo,
) -> bool {
    let Some((width, height)) = video(call) else {
        return false;
    };
    width == scanned.width
        && height == scanned.height
        && scanned.frames > 0
        && exists(call, scanned.frames - 1)
        && !exists(call, scanned.frames)
}

fn duration(
    call: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
    frames: usize,
) -> Option<f64> {
    if frames < 2 {
        return None;
    }
    let last = call("video.time_of_frame", json!({ "frame": frames - 1 })).ok()?;
    let first = call("video.time_of_frame", json!({ "frame": 0 })).ok()?;
    let last_time = last.get("time").and_then(Value::as_f64)?;
    let first_time = first.get("time").and_then(Value::as_f64)?;
    Some((last_time - first_time) * frames as f64 / (frames - 1) as f64)
}

pub fn format_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn run(
    call: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
    job: &mut dyn Job,
    options: ScanOptions,
) -> ScanResult {
    let mut ctx = SplitContext { call, job };
    run_with_context(&mut ctx, options)
}

pub fn run_with_context(ctx: &mut dyn ScanContext, options: ScanOptions) -> ScanResult {
    let Some((width, height)) = video(&mut |op, p| ctx.call(op, p)) else {
        return ScanResult::NoVideo;
    };
    ctx.progress(None, "Counting frames");
    let frames = frame_count(&mut |op, p| ctx.call(op, p));
    if frames == 0 {
        return ScanResult::Failed {
            message: "The video has no frames HikariSub can read.".to_owned(),
        };
    }

    let video_info = VideoInfo {
        width,
        height,
        frames,
    };
    let mut detector = Detector::new(options.sensitivity, options.min_gap);

    let mut from = 0usize;
    while from < frames {
        if ctx.cancelled() {
            return ScanResult::Cancelled { at: from, frames };
        }
        let progress_text = format!("Frame {} of {}", format_count(from), format_count(frames));
        ctx.progress(Some(from as f64 / frames as f64), &progress_text);

        let to = (from + BATCH - 1).min(frames - 1);
        let batch = match ctx.call(
            "video.frames",
            json!({ "from": from, "to": to, "maxEdge": EDGE }),
        ) {
            Ok(batch) => batch,
            Err(err) => {
                let message = if err.is_empty() {
                    "HikariSub didn't give the frames.".to_owned()
                } else {
                    err
                };
                return ScanResult::Failed { message };
            }
        };

        let w = batch.get("width").and_then(Value::as_u64).unwrap_or(0) as usize;
        let h = batch.get("height").and_then(Value::as_u64).unwrap_or(0) as usize;
        let count = w * h;
        if let Some(list) = batch.get("frames").and_then(Value::as_array) {
            for item in list {
                let Some(frame_idx) = item.get("frame").and_then(Value::as_u64) else {
                    continue;
                };
                let Some(data) = item.get("data").and_then(Value::as_str) else {
                    continue;
                };
                let mut pixels = base64::decode(data);
                if pixels.len() > count {
                    pixels.truncate(count);
                }
                detector.push(frame_idx as usize, pixels);
            }
        }
        from += BATCH;
    }

    let sensitivity = detector.sensitivity();
    let min_gap = detector.min_gap();
    ScanResult::Found(FoundResult {
        video: video_info,
        frames,
        keyframes: detector.into_keyframes(),
        duration: duration(&mut |op, p| ctx.call(op, p), frames),
        sensitivity,
        min_gap,
    })
}
