use crate::import::LoadedMacro;
use crate::model::{DialogAnswer, RanDialog, canonical_line_fields};
use hikari_plugin_api::ui::{DialogSpec, WidgetTree};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const PANEL_ID: &str = "chains";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyLevel {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocumentLine {
    pub id: u64,
    pub fields: BTreeMap<String, Value>,
}

impl DocumentLine {
    pub fn from_json_object(obj: &Map<String, Value>) -> Option<Self> {
        let id = obj.get("id").and_then(Value::as_u64)?;
        Some(Self {
            id,
            fields: canonical_line_fields(obj),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub selected: Vec<u64>,
    pub active: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RunMacroParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(rename = "macro")]
    pub macro_name: String,
    pub answers: Vec<DialogAnswer>,
    pub show: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct RunMacroResult {
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub log: String,
    #[serde(default)]
    pub dialogs: Option<Vec<RanDialog>>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct PanelEvent {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub widget: Option<String>,
    #[serde(default)]
    pub value: Value,
    #[serde(default)]
    pub panel: Option<String>,
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
}

pub trait Translate {
    fn t(&self, key: &str, args: &[&str]) -> String;
}

pub trait ReplayHost: Translate {
    fn lines(&mut self) -> Vec<DocumentLine>;
    fn selection(&mut self) -> Selection;
    fn select(&mut self, selected: &[u64], active: Option<u64>);
    fn ask_replay(&mut self, spec: &DialogSpec) -> (Option<String>, BTreeMap<String, Value>);
    fn group_begin(&mut self, name: &str);
    fn group_end(&mut self) -> usize;
    fn run_macro(&mut self, params: &RunMacroParams) -> Result<RunMacroResult, String>;
    fn run_command(&mut self, command: &str) -> Result<(), String>;
    fn job_begin(&mut self, title: &str) -> Option<u64>;
    fn job_progress(&mut self, id: Option<u64>, fraction: f64, text: &str);
    fn job_cancelled(&mut self, id: Option<u64>) -> bool;
}

pub trait Host: ReplayHost {
    fn supports_groups(&self) -> bool {
        true
    }
    fn read_data_file(&mut self, path: &str) -> Option<String>;
    fn write_data_file(&mut self, path: &str, text: &str) -> Result<(), String>;
    fn macros(&mut self) -> Vec<LoadedMacro>;
    fn command_name(&mut self, id: &str) -> Option<String>;
    fn render(&mut self, tree: &WidgetTree);
    fn show_panel(&mut self);
    fn ask(
        &mut self,
        dialog_id: &str,
        spec: &DialogSpec,
    ) -> (Option<String>, BTreeMap<String, Value>);
    fn pick_import_file(&mut self, title: &str, filter_name: &str) -> Option<(String, String)>;
    fn notify(&mut self, text: &str, level: NotifyLevel);
    fn revision(&mut self) -> Option<u64>;
    fn undo(&mut self) -> bool;
    fn show_log(&mut self);
}

pub struct HostDataFiles<'a, H: Host + ?Sized>(pub &'a mut H);

impl<H: Host + ?Sized> crate::store::DataFiles for HostDataFiles<'_, H> {
    fn read(&mut self, path: &str) -> Option<String> {
        self.0.read_data_file(path)
    }

    fn write(&mut self, path: &str, text: &str) -> Result<(), String> {
        self.0.write_data_file(path, text)
    }
}

pub fn translate_with<F>(raw_t: F, key: &str, args: &[&str]) -> String
where
    F: Fn(&str, &[String]) -> String,
{
    let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    if args.last().copied() == Some("1") {
        let one = format!("{key}_one");
        let text = raw_t(&one, &owned);
        if text != one {
            return text;
        }
    }
    raw_t(key, &owned)
}

pub fn parse_dialog_answer(raw: &str) -> (Option<String>, BTreeMap<String, Value>) {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return (None, BTreeMap::new());
    };
    if let Some(s) = val.as_str() {
        return (Some(s.to_owned()), BTreeMap::new());
    }
    let button = val.get("button").and_then(Value::as_str).map(str::to_owned);
    let mut values = BTreeMap::new();
    if let Some(map) = val.get("values").and_then(Value::as_object) {
        for (k, v) in map {
            values.insert(k.clone(), v.clone());
        }
    }
    (button, values)
}

pub fn parse_selection(val: &Value) -> Selection {
    let selected = val
        .get("selected")
        .or_else(|| val.get("lines"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    let active = val.get("active").and_then(Value::as_u64);
    Selection { selected, active }
}

#[cfg(target_arch = "wasm32")]
pub struct WasmHost {
    plugin_id: String,
    command_names: std::collections::HashMap<String, Option<String>>,
}

#[cfg(target_arch = "wasm32")]
impl WasmHost {
    pub fn new(plugin_id: String) -> Self {
        Self {
            plugin_id,
            command_names: std::collections::HashMap::new(),
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Translate for WasmHost {
    fn t(&self, key: &str, args: &[&str]) -> String {
        translate_with(hikari_plugin_api::i18n::t, key, args)
    }
}

#[cfg(target_arch = "wasm32")]
impl ReplayHost for WasmHost {
    fn lines(&mut self) -> Vec<DocumentLine> {
        const PAGE_SIZE: usize = 5000;
        for _attempt in 0..4 {
            let mut offset = 0usize;
            let mut revision: Option<u64> = None;
            let mut all = Vec::new();
            let mut consistent = true;
            loop {
                let Ok(page) = hikari_plugin_api::call(
                    "lines.list",
                    serde_json::json!({ "offset": offset, "limit": PAGE_SIZE }),
                ) else {
                    return Vec::new();
                };
                let rev = page.get("revision").and_then(Value::as_u64).unwrap_or(0);
                if let Some(expected) = revision {
                    if rev != expected {
                        consistent = false;
                        break;
                    }
                } else {
                    revision = Some(rev);
                }
                let batch = page
                    .get("lines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let count = batch.len();
                for item in &batch {
                    if let Some(obj) = item.as_object()
                        && let Some(line) = DocumentLine::from_json_object(obj)
                    {
                        all.push(line);
                    }
                }
                let total = page
                    .get("total")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let has_more = page
                    .get("has_more")
                    .and_then(Value::as_bool)
                    .unwrap_or_else(|| total.map_or(count == PAGE_SIZE, |t| all.len() < t));
                if !has_more || count == 0 {
                    break;
                }
                offset += count;
            }
            if consistent {
                return all;
            }
        }
        Vec::new()
    }

    fn selection(&mut self) -> Selection {
        hikari_plugin_api::call("selection.get", serde_json::json!({}))
            .map(|v| parse_selection(&v))
            .unwrap_or_default()
    }

    fn select(&mut self, selected: &[u64], active: Option<u64>) {
        let mut params = serde_json::json!({ "selected": selected });
        if let Some(a) = active {
            params["active"] = serde_json::json!(a);
        }
        let _ = hikari_plugin_api::call("selection.set", params);
    }

    fn ask_replay(&mut self, spec: &DialogSpec) -> (Option<String>, BTreeMap<String, Value>) {
        self.ask("replay", spec)
    }

    fn group_begin(&mut self, name: &str) {
        let _ =
            hikari_plugin_api::call("document.group_begin", serde_json::json!({ "name": name }));
    }

    fn group_end(&mut self) -> usize {
        hikari_plugin_api::call("document.group_end", serde_json::json!({}))
            .ok()
            .and_then(|v| v.get("steps").and_then(Value::as_u64))
            .unwrap_or(0) as usize
    }

    fn run_macro(&mut self, params: &RunMacroParams) -> Result<RunMacroResult, String> {
        let payload = serde_json::to_value(params).map_err(|e| e.to_string())?;
        let raw =
            hikari_plugin_api::call("automation.run_macro", payload).map_err(|e| e.message)?;
        serde_json::from_value(raw).map_err(|e| e.to_string())
    }

    fn run_command(&mut self, command: &str) -> Result<(), String> {
        hikari_plugin_api::call("commands.run", serde_json::json!({ "command": command }))
            .map(|_| ())
            .map_err(|e| e.message)
    }

    fn job_begin(&mut self, title: &str) -> Option<u64> {
        hikari_plugin_api::jobs::begin(title, true).ok()
    }

    fn job_progress(&mut self, id: Option<u64>, fraction: f64, text: &str) {
        if let Some(id) = id {
            let _ = hikari_plugin_api::jobs::progress(id, fraction, text);
        }
    }

    fn job_cancelled(&mut self, id: Option<u64>) -> bool {
        id.is_some_and(hikari_plugin_api::jobs::cancelled)
    }
}

#[cfg(target_arch = "wasm32")]
impl Host for WasmHost {
    fn read_data_file(&mut self, path: &str) -> Option<String> {
        let opened = hikari_plugin_api::files::call(
            "files.open",
            &serde_json::json!({ "place": "data", "path": path }).to_string(),
        )
        .ok()?;
        let opened: Value = serde_json::from_str(&opened).ok()?;
        let handle = opened.get("file").and_then(Value::as_str)?;
        let read = hikari_plugin_api::call(
            "files.read",
            serde_json::json!({ "file": handle, "encoding": "utf8" }),
        )
        .ok()?;
        read.get("data").and_then(Value::as_str).map(str::to_owned)
    }

    fn write_data_file(&mut self, path: &str, text: &str) -> Result<(), String> {
        let opened = hikari_plugin_api::files::call(
            "files.open",
            &serde_json::json!({ "place": "data", "path": path }).to_string(),
        )?;
        let opened: Value = serde_json::from_str(&opened).map_err(|e| e.to_string())?;
        let handle = opened
            .get("file")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing file handle".to_owned())?;
        hikari_plugin_api::call(
            "files.write",
            serde_json::json!({ "file": handle, "data": text, "encoding": "utf8" }),
        )
        .map(|_| ())
        .map_err(|e| e.message)
    }

    fn macros(&mut self) -> Vec<LoadedMacro> {
        hikari_plugin_api::call("automation.macros", serde_json::json!({}))
            .ok()
            .and_then(|v| v.get("macros").cloned())
            .and_then(|arr| serde_json::from_value(arr).ok())
            .unwrap_or_default()
    }

    fn command_name(&mut self, id: &str) -> Option<String> {
        if let Some(cached) = self.command_names.get(id) {
            return cached.clone();
        }
        if let Ok(listed) = hikari_plugin_api::call("commands.list", serde_json::json!({}))
            && let Some(arr) = listed.get("commands").and_then(Value::as_array)
        {
            for item in arr {
                if let (Some(cmd), Some(name)) = (
                    item.get("command").and_then(Value::as_str),
                    item.get("name").and_then(Value::as_str),
                ) {
                    self.command_names
                        .insert(cmd.to_owned(), Some(name.to_owned()));
                }
            }
        }
        self.command_names
            .entry(id.to_owned())
            .or_insert(None)
            .clone()
    }

    fn render(&mut self, tree: &WidgetTree) {
        let _ = hikari_plugin_api::ui::panel_render(PANEL_ID, tree);
    }

    fn show_panel(&mut self) {
        let panel = format!("plugin:{}/{PANEL_ID}", self.plugin_id);
        let _ = hikari_plugin_api::call("panels.open", serde_json::json!({ "panel": panel }));
    }

    fn ask(
        &mut self,
        dialog_id: &str,
        spec: &DialogSpec,
    ) -> (Option<String>, BTreeMap<String, Value>) {
        match hikari_plugin_api::ui::dialog_ask(dialog_id, spec) {
            Ok(raw) => parse_dialog_answer(&raw),
            Err(_) => (None, BTreeMap::new()),
        }
    }

    fn pick_import_file(&mut self, title: &str, filter_name: &str) -> Option<(String, String)> {
        let params = serde_json::json!({
            "title": title,
            "filters": [{ "name": filter_name, "patterns": ["*.json"] }],
        });
        let raw = hikari_plugin_api::files::call("files.pick", &params.to_string()).ok()?;
        let picked: Value = serde_json::from_str(&raw).ok()?;
        let handle = picked.get("file").and_then(Value::as_str)?;
        let name = picked
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_owned();
        let read = hikari_plugin_api::call(
            "files.read",
            serde_json::json!({ "file": handle, "encoding": "utf8" }),
        )
        .ok()?;
        let text = read.get("data").and_then(Value::as_str)?.to_owned();
        Some((text, name))
    }

    fn notify(&mut self, text: &str, level: NotifyLevel) {
        match level {
            NotifyLevel::Info => hikari_plugin_api::notify_info(true, text),
            NotifyLevel::Warning => hikari_plugin_api::notify_warning(true, text),
            NotifyLevel::Error => hikari_plugin_api::notify_error(true, text),
        }
    }

    fn revision(&mut self) -> Option<u64> {
        hikari_plugin_api::call("lines.list", serde_json::json!({ "offset": 0, "limit": 1 }))
            .ok()
            .and_then(|v| v.get("revision").and_then(Value::as_u64))
    }

    fn undo(&mut self) -> bool {
        hikari_plugin_api::call(
            "commands.run",
            serde_json::json!({ "command": "GLOBAL_UNDO" }),
        )
        .is_ok()
    }

    fn show_log(&mut self) {
        let _ = hikari_plugin_api::call("panels.open", serde_json::json!({ "panel": "Log" }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DialogAnswer, new_chain};
    use serde_json::json;

    #[test]
    fn translate_with_prefers_singular_when_last_arg_is_one() {
        let lookup = |key: &str, args: &[String]| match key {
            "steps" => format!("{} steps", args[0]),
            "steps_one" => "1 step".to_owned(),
            "import_holds" => format!("{} holds {} chains.", args[0], args[1]),
            "import_holds_one" => format!("{} holds 1 chain.", args[0]),
            "slot" => format!("slot {}", args[0]),
            other => other.to_owned(),
        };
        assert_eq!(translate_with(lookup, "steps", &["1"]), "1 step");
        assert_eq!(translate_with(lookup, "steps", &["3"]), "3 steps");
        assert_eq!(
            translate_with(lookup, "import_holds", &["f.json", "1"]),
            "f.json holds 1 chain."
        );
        assert_eq!(translate_with(lookup, "slot", &["1"]), "slot 1");
    }

    #[test]
    fn serialized_payloads_keep_empty_lists_as_json_arrays() {
        let params = RunMacroParams {
            file: Some("f.lua".to_owned()),
            macro_name: "Glow".to_owned(),
            answers: Vec::new(),
            show: "never",
        };
        let encoded = serde_json::to_value(&params).unwrap();
        assert!(encoded["answers"].is_array());
        assert_eq!(encoded["answers"], json!([]));

        let ans = DialogAnswer {
            values: BTreeMap::new(),
            button: "OK".to_owned(),
            controls: Some(Vec::new()),
            key: None,
        };
        let ans_val = serde_json::to_value(&ans).unwrap();
        assert_eq!(ans_val["controls"], json!([]));
        assert_eq!(ans_val["values"], json!({}));

        let chain = new_chain("Empty");
        assert_eq!(serde_json::to_value(&chain).unwrap()["steps"], json!([]));
    }

    #[test]
    fn parse_dialog_answer_and_selection_handle_expected_shapes() {
        let (btn, vals) = parse_dialog_answer(r#"{"button":"run","values":{"s1-d1-n":7}}"#);
        assert_eq!(btn.as_deref(), Some("run"));
        assert_eq!(vals.get("s1-d1-n"), Some(&json!(7)));

        let sel = parse_selection(&json!({ "selected": [2, 5], "active": 2 }));
        assert_eq!(
            sel,
            Selection {
                selected: vec![2, 5],
                active: Some(2),
            }
        );

        let harness_sel = parse_selection(&json!({ "lines": [3] }));
        assert_eq!(
            harness_sel,
            Selection {
                selected: vec![3],
                active: None,
            }
        );
    }
}
