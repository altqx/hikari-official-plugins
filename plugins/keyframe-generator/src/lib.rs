pub mod base64;
pub mod detect;
pub mod scan;
pub mod view;

use hikari_plugin_api::{LogLevel, Value, json, ui::WidgetTree};

use crate::detect::{DEFAULT_MIN_GAP, DEFAULT_SENSITIVITY};
use crate::scan::{ScanContext, ScanOptions, ScanResult};
use crate::view::{Applied, Note, PanelState};

pub const PANEL_ID: &str = "keyframes";

pub trait Host {
    fn call(&mut self, operation: &str, params: Value) -> Result<Value, String>;
    fn get_setting(&self, id: &str) -> Option<Value>;
    fn set_setting(&mut self, id: &str, value: Value);
    fn render_panel(&mut self, panel_id: &str, tree: WidgetTree);
    fn show_panel(&mut self, panel_id: &str);
    fn notify(&mut self, level: LogLevel, text: &str);
    fn job_begin(&mut self, title: &str) -> Result<u64, String>;
    fn job_progress(&mut self, id: u64, fraction: Option<f64>, text: &str);
    fn job_cancelled(&mut self, id: u64) -> bool;
    fn pick_save_file(&mut self, title: &str, name: &str) -> Option<(String, String)>;
}

struct HostScanContext<'a, H: Host + ?Sized> {
    host: &'a mut H,
    id: Option<u64>,
}

impl<H: Host + ?Sized> ScanContext for HostScanContext<'_, H> {
    fn call(&mut self, operation: &str, params: Value) -> Result<Value, String> {
        self.host.call(operation, params)
    }

    fn progress(&mut self, fraction: Option<f64>, text: &str) {
        if let Some(id) = self.id {
            self.host.job_progress(id, fraction, text);
        }
    }

    fn cancelled(&mut self) -> bool {
        self.id.is_some_and(|id| self.host.job_cancelled(id))
    }
}

#[derive(Default)]
pub struct KeyframePlugin {
    state: PanelState,
}

impl KeyframePlugin {
    pub fn init(&mut self) -> Vec<String> {
        vec!["scan".to_owned()]
    }

    pub fn run_command(&mut self, host: &mut dyn Host, id: &str) -> Result<Value, String> {
        match id {
            "scan" => {
                host.show_panel(PANEL_ID);
                let job_id = host.job_begin("Finding keyframes").ok();
                self.find(host, job_id);
                Ok(Value::Null)
            }
            _ => Err(format!("unknown command: {id}")),
        }
    }

    pub fn on_event(&mut self, host: &mut dyn Host, name: &str, data: &Value) {
        let is_panel_event = matches!(
            name,
            "panel.event" | "panel.click" | "panel:keyframes" | "panel.keyframes"
        );
        if !is_panel_event {
            return;
        }
        if let Some(panel) = data.get("panel").and_then(Value::as_str)
            && panel != PANEL_ID
        {
            return;
        }
        let kind = data
            .get("kind")
            .and_then(Value::as_str)
            .or_else(|| (name == "panel.click").then_some("click"));
        let widget = data.get("widget").and_then(Value::as_str);

        match (kind, widget) {
            (Some("show"), _) => self.refresh(host),
            (Some("change"), Some("sensitivity")) => {
                if let Some(v) = data.get("value").and_then(Value::as_f64) {
                    host.set_setting("sensitivity", json!((v + 0.5).floor() as i64));
                }
            }
            (Some("change"), Some("min-gap")) => {
                if let Some(v) = data.get("value").and_then(Value::as_f64) {
                    host.set_setting("min-gap", json!((v + 0.5).floor() as i64));
                }
            }
            (Some("click"), Some("find")) => self.action_find(host),
            (Some("click"), Some("set")) => self.action_set(host),
            (Some("click"), Some("save")) => self.action_save(host),
            _ => {}
        }
    }

    fn settings(&self, host: &dyn Host) -> ScanOptions {
        let sensitivity = host
            .get_setting("sensitivity")
            .and_then(|v| v.as_i64())
            .map(|v| v as i32)
            .unwrap_or(DEFAULT_SENSITIVITY);
        let min_gap = host
            .get_setting("min-gap")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_MIN_GAP);
        ScanOptions {
            sensitivity,
            min_gap,
        }
    }

    fn render(&self, host: &mut dyn Host) {
        let settings = self.settings(host);
        host.render_panel(PANEL_ID, view::tree(&self.state, settings));
    }

    fn refresh(&mut self, host: &mut dyn Host) {
        let mut call = |op: &str, params: Value| host.call(op, params);
        self.state.video = scan::video(&mut call).is_some();
        self.render(host);
    }

    fn find(&mut self, host: &mut dyn Host, job_id: Option<u64>) {
        self.state.busy = true;
        self.state.note = None;
        self.state.applied = None;
        self.state.video = true;
        self.render(host);

        let options = self.settings(host);
        let result = {
            let mut ctx = HostScanContext { host, id: job_id };
            scan::run_with_context(&mut ctx, options)
        };

        self.state.busy = false;
        match result {
            ScanResult::Found(found) => {
                self.state.result = Some(found);
            }
            ScanResult::Cancelled { at, frames } => {
                self.state.note = Some(Note {
                    text: format!(
                        "Cancelled at frame {} of {}. Nothing was changed.",
                        scan::format_count(at),
                        scan::format_count(frames)
                    ),
                    style: Some("muted".to_owned()),
                });
            }
            ScanResult::NoVideo => {
                self.state.video = false;
            }
            ScanResult::Failed { message } => {
                self.state.note = Some(Note {
                    text: format!("Couldn’t finish: {message}"),
                    style: None,
                });
            }
        }
        self.render(host);
    }

    fn still_the_video(&mut self, host: &mut dyn Host) -> bool {
        let Some(video) = self.state.result.as_ref().map(|r| r.video.clone()) else {
            return false;
        };
        let same = {
            let mut call = |op: &str, params: Value| host.call(op, params);
            scan::same_video(&mut call, &video)
        };
        if same {
            return true;
        }
        self.state.result = None;
        self.state.applied = None;
        self.state.note = Some(Note {
            text: "The open video changed since the scan. Find keyframes again.".to_owned(),
            style: None,
        });
        self.refresh(host);
        false
    }

    fn set_keyframes(&self, host: &mut dyn Host, file: Option<&str>) -> bool {
        let Some(result) = &self.state.result else {
            return false;
        };
        let params = match file {
            Some(path) => json!({ "frames": result.keyframes, "file": path }),
            None => json!({ "frames": result.keyframes }),
        };
        match host.call("video.set_keyframes", params) {
            Ok(_) => true,
            Err(err) => {
                host.notify(
                    LogLevel::Error,
                    &format!("Couldn’t set the keyframes: {err}"),
                );
                false
            }
        }
    }

    fn action_find(&mut self, host: &mut dyn Host) {
        let Ok(job_id) = host.job_begin("Finding keyframes") else {
            host.notify(
                LogLevel::Warning,
                "Run Automation › Keyframe generator › Find keyframes: this HikariSub can’t scan from the panel.",
            );
            return;
        };
        self.find(host, Some(job_id));
    }

    fn action_set(&mut self, host: &mut dyn Host) {
        if self.state.result.is_some()
            && self.still_the_video(host)
            && self.set_keyframes(host, None)
        {
            self.state.applied = Some(Applied { saved: None });
            self.render(host);
        }
    }

    fn action_save(&mut self, host: &mut dyn Host) {
        if self.state.result.is_none() || !self.still_the_video(host) {
            return;
        }
        if let Some((file, name)) = host.pick_save_file("Save keyframes", "keyframes.txt")
            && self.set_keyframes(host, Some(&file))
        {
            self.state.applied = Some(Applied { saved: Some(name) });
            self.render(host);
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::sync::{Mutex, OnceLock};

    use super::{Host, KeyframePlugin};
    use hikari_plugin_api::{
        HikariPlugin, InitContext, LogLevel, Value, call, files, jobs, json, notify_error,
        notify_info, notify_warning, settings, ui,
    };

    fn state() -> &'static Mutex<KeyframePlugin> {
        static STATE: OnceLock<Mutex<KeyframePlugin>> = OnceLock::new();
        STATE.get_or_init(|| Mutex::new(KeyframePlugin::default()))
    }

    struct WasmHost;

    impl Host for WasmHost {
        fn call(&mut self, operation: &str, params: Value) -> Result<Value, String> {
            call(operation, params).map_err(|e| e.message)
        }

        fn get_setting(&self, id: &str) -> Option<Value> {
            settings::get(id).and_then(|raw| serde_json::from_str(&raw).ok())
        }

        fn set_setting(&mut self, id: &str, value: Value) {
            let _ = settings::set(id, &value.to_string());
        }

        fn render_panel(&mut self, panel_id: &str, tree: ui::WidgetTree) {
            let _ = ui::panel_render(panel_id, &tree);
        }

        fn show_panel(&mut self, panel_id: &str) {
            let _ = call(
                "panels.open",
                json!({ "panel": format!("plugin:hikarisub.keyframe-generator/{panel_id}") }),
            );
        }

        fn notify(&mut self, level: LogLevel, text: &str) {
            match level {
                LogLevel::Info => notify_info(true, text),
                LogLevel::Warning => notify_warning(true, text),
                LogLevel::Error => notify_error(true, text),
            }
        }

        fn job_begin(&mut self, title: &str) -> Result<u64, String> {
            jobs::begin(title, true)
        }

        fn job_progress(&mut self, id: u64, fraction: Option<f64>, text: &str) {
            let _ = jobs::progress(id, fraction.unwrap_or(-1.0), text);
        }

        fn job_cancelled(&mut self, id: u64) -> bool {
            jobs::cancelled(id)
        }

        fn pick_save_file(&mut self, title: &str, name: &str) -> Option<(String, String)> {
            let raw = files::call(
                "files.pick",
                &json!({
                    "title": title,
                    "save": true,
                    "name": name,
                    "filters": [{ "name": "Keyframes", "patterns": ["*.txt"] }]
                })
                .to_string(),
            )
            .ok()?;
            let picked: Value = serde_json::from_str(&raw).ok()?;
            let file = picked.get("file").and_then(Value::as_str)?.to_owned();
            let picked_name = picked.get("name").and_then(Value::as_str)?.to_owned();
            Some((file, picked_name))
        }
    }

    struct KeyframeWasm;

    impl HikariPlugin for KeyframeWasm {
        fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
            let mut plugin = state().lock().unwrap();
            Ok(plugin.init())
        }

        fn run_command(id: &str, _args: Value, _context: Value) -> Result<Value, String> {
            let mut plugin = state().lock().unwrap();
            plugin.run_command(&mut WasmHost, id)
        }

        fn on_event(name: &str, data: Value) -> Result<(), String> {
            let mut plugin = state().lock().unwrap();
            plugin.on_event(&mut WasmHost, name, &data);
            Ok(())
        }
    }

    hikari_plugin_api::export_plugin!(KeyframeWasm);
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use hikari_plugin_api::{
        LogLevel, Value, json,
        ui::{WidgetKind, WidgetNode, WidgetTree},
    };

    use super::{Host, KeyframePlugin, PANEL_ID, base64, detect, scan, view};
    use crate::scan::{FoundResult, Job, ScanOptions, ScanResult, VideoInfo};
    use crate::view::{Applied, PanelState};

    const SIZE: usize = 64 * 36;

    fn encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let a = u32::from(chunk[0]);
            let b = chunk.get(1).copied().map(u32::from);
            let c = chunk.get(2).copied().map(u32::from);
            let v = (a << 16) | (b.unwrap_or(0) << 8) | c.unwrap_or(0);
            out.push(ALPHABET[((v >> 18) & 63) as usize] as char);
            out.push(ALPHABET[((v >> 12) & 63) as usize] as char);
            out.push(match b {
                Some(_) => ALPHABET[((v >> 6) & 63) as usize] as char,
                None => '=',
            });
            out.push(match c {
                Some(_) => ALPHABET[(v & 63) as usize] as char,
                None => '=',
            });
        }
        out
    }

    fn shot(seed: usize) -> Vec<u8> {
        (1..=SIZE)
            .map(|i| ((seed * 37 + (i % 64) * seed + (i / 64) * 3) % 256) as u8)
            .collect()
    }

    fn moving(base: &[u8], frame: usize) -> Vec<u8> {
        let delta = (frame % 3) as u8;
        base.iter().map(|&p| p.saturating_add(delta)).collect()
    }

    fn scan_shots(cuts: &[usize], length: usize, options: ScanOptions) -> Vec<usize> {
        let cut_set: HashSet<usize> = cuts.iter().copied().collect();
        let mut d = detect::Detector::new(options.sensitivity, options.min_gap);
        let mut seed = 1usize;
        for frame in 0..length {
            if cut_set.contains(&frame) {
                seed += 1;
            }
            d.push(frame, moving(&shot(seed), frame));
        }
        d.into_keyframes()
    }

    #[test]
    fn base64_decodes_every_padding_length() {
        let cases: &[&[u8]] = &[
            &[],
            &[0],
            &[255, 1],
            &[1, 2, 3],
            &[9, 200, 17, 4],
            &[0, 0, 0, 0, 0],
        ];
        for bytes in cases {
            assert_eq!(base64::decode(&encode(bytes)), *bytes);
        }
    }

    #[test]
    fn base64_decodes_all_byte_values() {
        let bytes: Vec<u8> = (0..=255).collect();
        let out = base64::decode(&encode(&bytes));
        assert_eq!(out.len(), 256);
        assert_eq!(out[0], 0);
        assert_eq!(out[255], 255);
        assert_eq!(out, bytes);
    }

    #[test]
    fn first_frame_is_a_keyframe() {
        assert_eq!(scan_shots(&[], 20, ScanOptions::default()), vec![0]);
    }

    #[test]
    fn hard_cuts_become_keyframes() {
        assert_eq!(
            scan_shots(&[30, 75], 120, ScanOptions::default()),
            vec![0, 30, 75]
        );
    }

    #[test]
    fn motion_within_a_shot_is_not_a_cut() {
        let mut d = detect::Detector::new(detect::DEFAULT_SENSITIVITY, detect::DEFAULT_MIN_GAP);
        for frame in 0..60 {
            d.push(frame, moving(&shot(3), frame));
        }
        assert_eq!(d.keyframes(), &[0]);
    }

    #[test]
    fn minimum_gap_drops_cut_too_close_to_last() {
        assert_eq!(
            scan_shots(
                &[30, 34],
                60,
                ScanOptions {
                    sensitivity: 50,
                    min_gap: 10
                }
            ),
            vec![0, 30]
        );
        assert_eq!(
            scan_shots(
                &[30, 34],
                60,
                ScanOptions {
                    sensitivity: 50,
                    min_gap: 2
                }
            ),
            vec![0, 30, 34]
        );
    }

    #[test]
    fn higher_sensitivity_lowers_thresholds() {
        let low = detect::thresholds(20);
        let mid = detect::thresholds(50);
        let high = detect::thresholds(80);
        assert!(high.difference < mid.difference && mid.difference < low.difference);
        assert!(high.histogram < low.histogram);
    }

    struct FakeVideo {
        length: usize,
        shots: Vec<usize>,
        calls: Vec<String>,
    }

    impl FakeVideo {
        fn new(length: usize, cuts: &[usize]) -> Self {
            let cut_set: HashSet<usize> = cuts.iter().copied().collect();
            let mut shots = Vec::with_capacity(length);
            let mut seed = 1usize;
            for frame in 0..length {
                if cut_set.contains(&frame) {
                    seed += 1;
                }
                shots.push(seed);
            }
            Self {
                length,
                shots,
                calls: Vec::new(),
            }
        }

        fn call(&mut self, op: &str, params: Value) -> Result<Value, String> {
            self.calls.push(op.to_owned());
            match op {
                "video.info" => Ok(json!({
                    "open": self.length > 0,
                    "width": 1920,
                    "height": 1080
                })),
                "video.time_of_frame" => {
                    let frame = params["frame"].as_u64().unwrap();
                    Ok(json!({ "time": (frame * 1001) / 24 }))
                }
                "video.frames" => {
                    let from = params["from"].as_u64().unwrap() as usize;
                    let to = params["to"].as_u64().unwrap() as usize;
                    if from >= self.length || to >= self.length {
                        return Err("no frame".to_owned());
                    }
                    let mut frames = Vec::with_capacity(to - from + 1);
                    for (offset, &seed) in self.shots[from..=to].iter().enumerate() {
                        let frame = from + offset;
                        let pixels = moving(&shot(seed), frame);
                        frames.push(json!({ "frame": frame, "data": encode(&pixels) }));
                    }
                    Ok(json!({
                        "width": 64,
                        "height": 36,
                        "format": "luma",
                        "frames": frames
                    }))
                }
                other => Err(format!("unexpected op {other}")),
            }
        }
    }

    struct MockJob {
        cancel_after: Option<usize>,
        polls: usize,
        progress: Vec<String>,
    }

    impl MockJob {
        fn new(cancel_after: Option<usize>) -> Self {
            Self {
                cancel_after,
                polls: 0,
                progress: Vec::new(),
            }
        }
    }

    impl Job for MockJob {
        fn progress(&mut self, _fraction: Option<f64>, text: &str) {
            self.progress.push(text.to_owned());
        }

        fn cancelled(&mut self) -> bool {
            self.polls += 1;
            self.cancel_after.is_some_and(|n| self.polls > n)
        }
    }

    #[test]
    fn frame_count_is_found_without_one_in_video_info() {
        for length in [1, 2, 3, 255, 256, 257, 600] {
            let mut video = FakeVideo::new(length, &[]);
            assert_eq!(scan::frame_count(&mut |op, p| video.call(op, p)), length);
        }
    }

    #[test]
    fn scan_reads_every_frame_in_batches_and_finds_cuts() {
        let mut video = FakeVideo::new(600, &[100, 300, 450]);
        let mut job = MockJob::new(None);
        let result = scan::run(
            &mut |op, p| video.call(op, p),
            &mut job,
            ScanOptions {
                sensitivity: 50,
                min_gap: 10,
            },
        );
        let ScanResult::Found(found) = result else {
            panic!("expected Found, got {result:?}");
        };
        assert_eq!(found.frames, 600);
        assert_eq!(found.keyframes, vec![0, 100, 300, 450]);
        assert_eq!(found.sensitivity, 50);
        assert_eq!(found.min_gap, 10);
        assert!((found.duration.unwrap() - 600.0 * 1001.0 / 24.0).abs() < 50.0);
        assert_eq!(
            job.progress.first().map(String::as_str),
            Some("Counting frames")
        );
        assert_eq!(
            job.progress.last().map(String::as_str),
            Some("Frame 512 of 600")
        );
    }

    #[test]
    fn cancel_stops_scan_between_batches() {
        let mut video = FakeVideo::new(600, &[100]);
        let mut job = MockJob::new(Some(1));
        let result = scan::run(
            &mut |op, p| video.call(op, p),
            &mut job,
            ScanOptions::default(),
        );
        assert_eq!(
            result,
            ScanResult::Cancelled {
                at: 256,
                frames: 600
            }
        );
    }

    #[test]
    fn without_a_video_scan_reads_nothing() {
        let mut video = FakeVideo::new(0, &[]);
        let mut job = MockJob::new(None);
        let result = scan::run(
            &mut |op, p| video.call(op, p),
            &mut job,
            ScanOptions::default(),
        );
        assert_eq!(result, ScanResult::NoVideo);
        assert_eq!(video.calls.len(), 1);
    }

    #[test]
    fn same_video_matches_size_and_length() {
        let mut video = FakeVideo::new(300, &[]);
        assert!(scan::same_video(
            &mut |op, p| video.call(op, p),
            &VideoInfo {
                width: 1920,
                height: 1080,
                frames: 300
            }
        ));
        assert!(!scan::same_video(
            &mut |op, p| video.call(op, p),
            &VideoInfo {
                width: 1920,
                height: 1080,
                frames: 301
            }
        ));
        assert!(!scan::same_video(
            &mut |op, p| video.call(op, p),
            &VideoInfo {
                width: 1280,
                height: 720,
                frames: 300
            }
        ));
    }

    #[test]
    fn counts_group_their_thousands() {
        assert_eq!(scan::format_count(7), "7");
        assert_eq!(scan::format_count(820), "820");
        assert_eq!(scan::format_count(34_046), "34,046");
        assert_eq!(scan::format_count(1_234_567), "1,234,567");
    }

    fn find_widget<'a>(tree: &'a WidgetTree, id: &str) -> Option<&'a WidgetNode> {
        tree.nodes
            .iter()
            .find(|node| node.id.as_deref() == Some(id))
    }

    fn collect_texts(tree: &WidgetTree) -> Vec<String> {
        let mut out = Vec::new();
        for node in &tree.nodes {
            match &node.kind {
                WidgetKind::Label(w) => out.push(w.text.clone()),
                WidgetKind::Button(w) => out.push(w.text.clone()),
                WidgetKind::Empty(w) => out.push(w.text.clone()),
                WidgetKind::Group(w) => out.push(w.title.clone()),
                _ => {}
            }
        }
        out
    }

    fn has_text(tree: &WidgetTree, needle: &str) -> bool {
        collect_texts(tree).iter().any(|t| t.contains(needle))
    }

    fn assert_tree_valid(tree: &WidgetTree) {
        let mut visited = vec![false; tree.nodes.len()];
        let mut seen_ids = HashSet::new();
        let mut stack = vec![tree.root as usize];
        while let Some(idx) = stack.pop() {
            assert!(idx < tree.nodes.len(), "child index out of bounds");
            assert!(!visited[idx], "cycle or shared node");
            visited[idx] = true;
            let node = &tree.nodes[idx];
            if let Some(id) = &node.id {
                assert!(seen_ids.insert(id.as_str()), "duplicate id {id}");
            }
            match &node.kind {
                WidgetKind::Row(children) | WidgetKind::Column(children) => {
                    stack.extend(children.iter().map(|&c| c as usize));
                }
                WidgetKind::Group(g) => {
                    stack.extend(g.children.iter().map(|&c| c as usize));
                }
                _ => {}
            }
        }
        assert!(visited.into_iter().all(|v| v), "unreachable widget node");
    }

    fn sample_result() -> FoundResult {
        FoundResult {
            video: VideoInfo {
                width: 1920,
                height: 1080,
                frames: 34_046,
            },
            frames: 34_046,
            keyframes: (1..=412).map(|i| i * 80).collect(),
            duration: Some(1_420_000.0),
            sensitivity: 50,
            min_gap: 10,
        }
    }

    #[test]
    fn panel_waits_for_a_video() {
        let tree = view::tree(&PanelState::default(), ScanOptions::default());
        assert_tree_valid(&tree);
        let WidgetKind::Column(root_children) = &tree.nodes[tree.root as usize].kind else {
            panic!("root should be column");
        };
        assert!(matches!(
            tree.nodes[root_children[0] as usize].kind,
            WidgetKind::Empty(_)
        ));
        assert!(find_widget(&tree, "find").unwrap().disabled);
        assert!(find_widget(&tree, "sensitivity").unwrap().disabled);
    }

    #[test]
    fn panel_shows_settings_and_find_keyframes() {
        let state = PanelState {
            video: true,
            ..PanelState::default()
        };
        let tree = view::tree(&state, ScanOptions::default());
        assert_tree_valid(&tree);
        let find = find_widget(&tree, "find").unwrap();
        assert!(!find.disabled);
        let WidgetKind::Button(btn) = &find.kind else {
            panic!("find should be button");
        };
        assert_eq!(btn.style.as_deref(), Some("primary"));
        assert_eq!(btn.text, "Find keyframes");

        let WidgetKind::Slider(slider) = &find_widget(&tree, "sensitivity").unwrap().kind else {
            panic!("sensitivity should be slider");
        };
        assert_eq!(slider.value, 50.0);

        let WidgetKind::Number(number) = &find_widget(&tree, "min-gap").unwrap().kind else {
            panic!("min-gap should be number");
        };
        assert_eq!(number.value, 10.0);
        assert!(find_widget(&tree, "set").is_none());
    }

    #[test]
    fn while_scanning_controls_wait_and_job_card_has_cancel() {
        let state = PanelState {
            video: true,
            busy: true,
            result: Some(sample_result()),
            ..PanelState::default()
        };
        let tree = view::tree(&state, ScanOptions::default());
        assert_tree_valid(&tree);
        assert!(find_widget(&tree, "find").unwrap().disabled);
        assert!(find_widget(&tree, "min-gap").unwrap().disabled);
        assert!(has_text(&tree, "Cancel it in the card"));
        assert!(find_widget(&tree, "set").is_none());
    }

    #[test]
    fn result_changes_nothing_until_set_or_save() {
        let state = PanelState {
            video: true,
            result: Some(sample_result()),
            ..PanelState::default()
        };
        let tree = view::tree(&state, ScanOptions::default());
        assert_tree_valid(&tree);
        assert!(has_text(&tree, "Found 412 keyframes"));
        assert!(has_text(
            &tree,
            "In 34,046 frames: a shot every 3.4 s on average."
        ));
        assert!(has_text(&tree, "Sensitivity 50 · minimum gap 10 frames"));
        assert!(!find_widget(&tree, "set").unwrap().disabled);
        assert!(find_widget(&tree, "save").is_some());
        let WidgetKind::Button(btn) = &find_widget(&tree, "find").unwrap().kind else {
            panic!("find should be button");
        };
        assert_eq!(btn.text, "Find keyframes again");
    }

    #[test]
    fn after_saving_panel_says_where() {
        let state = PanelState {
            video: true,
            result: Some(sample_result()),
            applied: Some(Applied {
                saved: Some("ep05_keyframes.txt".to_owned()),
            }),
            ..PanelState::default()
        };
        let tree = view::tree(&state, ScanOptions::default());
        assert_tree_valid(&tree);
        assert!(has_text(&tree, "Saved as ep05_keyframes.txt."));
        assert!(find_widget(&tree, "set").unwrap().disabled);
    }

    struct MockHost {
        video: FakeVideo,
        settings: HashMap<String, Value>,
        rendered: Vec<(String, WidgetTree)>,
        shown: Vec<String>,
        notifications: Vec<(LogLevel, String)>,
        set_keyframes_calls: Vec<Value>,
        picked_file: Option<(String, String)>,
        allow_job: bool,
    }

    impl Host for MockHost {
        fn call(&mut self, operation: &str, params: Value) -> Result<Value, String> {
            if operation == "video.set_keyframes" {
                self.set_keyframes_calls.push(params);
                return Ok(json!({}));
            }
            self.video.call(operation, params)
        }

        fn get_setting(&self, id: &str) -> Option<Value> {
            self.settings.get(id).cloned()
        }

        fn set_setting(&mut self, id: &str, value: Value) {
            self.settings.insert(id.to_owned(), value);
        }

        fn render_panel(&mut self, panel_id: &str, tree: WidgetTree) {
            assert_tree_valid(&tree);
            self.rendered.push((panel_id.to_owned(), tree));
        }

        fn show_panel(&mut self, panel_id: &str) {
            self.shown.push(panel_id.to_owned());
        }

        fn notify(&mut self, level: LogLevel, text: &str) {
            self.notifications.push((level, text.to_owned()));
        }

        fn job_begin(&mut self, _title: &str) -> Result<u64, String> {
            if self.allow_job {
                Ok(1)
            } else {
                Err("refused".to_owned())
            }
        }

        fn job_progress(&mut self, _id: u64, _fraction: Option<f64>, _text: &str) {}

        fn job_cancelled(&mut self, _id: u64) -> bool {
            false
        }

        fn pick_save_file(&mut self, _title: &str, _name: &str) -> Option<(String, String)> {
            self.picked_file.clone()
        }
    }

    #[test]
    fn plugin_command_and_panel_events_drive_scan_set_and_save() {
        let mut host = MockHost {
            video: FakeVideo::new(120, &[30, 75]),
            settings: HashMap::from([
                ("sensitivity".to_owned(), json!(50)),
                ("min-gap".to_owned(), json!(10)),
            ]),
            rendered: Vec::new(),
            shown: Vec::new(),
            notifications: Vec::new(),
            set_keyframes_calls: Vec::new(),
            picked_file: Some(("handle-1".to_owned(), "ep01_keyframes.txt".to_owned())),
            allow_job: true,
        };
        let mut plugin = KeyframePlugin::default();
        assert_eq!(plugin.init(), vec!["scan"]);

        plugin.run_command(&mut host, "scan").expect("scan");
        assert_eq!(host.shown, vec![PANEL_ID]);
        let last_tree = &host.rendered.last().unwrap().1;
        assert!(has_text(last_tree, "Found 3 keyframes"));

        plugin.on_event(
            &mut host,
            "panel.event",
            &json!({"panel": PANEL_ID, "kind": "change", "widget": "sensitivity", "value": 64.6}),
        );
        assert_eq!(host.settings.get("sensitivity"), Some(&json!(65)));

        plugin.on_event(
            &mut host,
            "panel.event",
            &json!({"panel": PANEL_ID, "kind": "click", "widget": "save"}),
        );
        assert_eq!(
            host.set_keyframes_calls,
            vec![json!({"frames": [0, 30, 75], "file": "handle-1"})]
        );
        let saved_tree = &host.rendered.last().unwrap().1;
        assert!(has_text(saved_tree, "Saved as ep01_keyframes.txt."));

        host.allow_job = false;
        plugin.on_event(
            &mut host,
            "panel.click",
            &json!({"panel": PANEL_ID, "kind": "click", "widget": "find"}),
        );
        assert_eq!(host.notifications.len(), 1);
        assert_eq!(host.notifications[0].0, LogLevel::Warning);
    }
}
