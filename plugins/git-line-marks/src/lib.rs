pub mod ass;
pub mod compare;
pub mod diff;
pub mod marks;
pub mod panel;

use hikari_plugin_api::{Value, ui};

use crate::compare::{CompareHost, DocumentMeta, DocumentSnapshot, HostError, VcsRefs, VcsShow};
use crate::marks::Mark;
use crate::panel::{PanelState, ProblemInfo};

pub trait Host: CompareHost {
    fn get_setting(&self, id: &str) -> Option<Value>;
    fn set_setting(&mut self, id: &str, value: Value);
    fn subscribe(&mut self, event: &str) -> Result<(), String>;
    fn render_panel(&mut self, panel_id: &str, tree: ui::WidgetTree);
    fn show_panel(&mut self, panel_id: &str);
    fn documents_get(&mut self) -> Result<Option<DocumentMeta>, HostError>;
    fn vcs_refs(&mut self, limit: u32) -> Result<VcsRefs, HostError>;
    fn run_command(&mut self, command: &str);
    fn set_selection(&mut self, lines: &[i64], active: i64);
}

fn folder_of(path: Option<&str>) -> String {
    let Some(p) = path else {
        return String::new();
    };
    match p.rfind(['/', '\\']) {
        Some(idx) => p[..idx].to_owned(),
        None => p.to_owned(),
    }
}

fn quoted(path: &str) -> String {
    if path
        .chars()
        .any(|c| c.is_whitespace() || c == '\'' || c == '"')
    {
        format!("\"{}\"", path.replace('"', "\\\""))
    } else {
        path.to_owned()
    }
}

fn extract_single_quoted(message: &str) -> Option<&str> {
    let start = message.find('\'')?;
    let rest = &message[start + 1..];
    let end = rest.find('\'')?;
    Some(&rest[..end])
}

fn problem_from_error(err: &HostError, document: Option<&DocumentMeta>) -> ProblemInfo {
    let state = compare::problem(Some(err));
    let message = (!err.message.is_empty()).then(|| err.message.clone());
    if state == "unsafe_repository" {
        let folder = message
            .as_deref()
            .and_then(extract_single_quoted)
            .map(str::to_owned)
            .unwrap_or_else(|| folder_of(document.and_then(|d| d.path.as_deref())));
        let command = format!(
            "git config --global --add safe.directory {}",
            quoted(&folder)
        );
        return ProblemInfo {
            state,
            message,
            folder: Some(folder),
            command: Some(command),
        };
    }
    ProblemInfo {
        state,
        message,
        folder: None,
        command: None,
    }
}

pub struct PluginController {
    pub state: PanelState,
}

impl Default for PluginController {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginController {
    pub fn new() -> Self {
        Self {
            state: PanelState {
                on_save: true,
                ..PanelState::default()
            },
        }
    }

    pub fn init<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        initial_settings: &Value,
    ) -> Result<Vec<String>, String> {
        let last_ref = initial_settings
            .get("last-ref")
            .cloned()
            .or_else(|| host.get_setting("last-ref"))
            .and_then(|v| v.as_str().map(str::to_owned))
            .filter(|s| !s.is_empty());

        let on_save = initial_settings
            .get("refresh-on-save")
            .cloned()
            .or_else(|| host.get_setting("refresh-on-save"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        self.state.picked = last_ref;
        self.state.on_save = on_save;

        // HikariSub versions before #1114 may refuse document.saved.
        let _ = host.subscribe("document.saved");
        host.subscribe("documents.changed")?;

        Ok(vec!["refresh".to_owned(), "clear".to_owned()])
    }

    fn render<H: Host + ?Sized>(&self, host: &mut H) {
        let tree = panel::build_tree(&self.state, |k, a| host.translate(k, a));
        host.render_panel(panel::ID, tree);
    }

    fn load_refs<H: Host + ?Sized>(&mut self, host: &mut H) {
        self.state.refs = None;
        self.state.problem = None;
        let doc = host.documents_get().ok().flatten();
        self.state.title = doc.as_ref().map(|d| d.title.clone());
        let Some(document) = doc else {
            return;
        };
        if document.format != "ass" {
            self.state.problem = Some(ProblemInfo {
                state: "not_ass",
                message: None,
                folder: None,
                command: None,
            });
            return;
        }
        if document.path.is_none() {
            self.state.problem = Some(ProblemInfo {
                state: "no_path",
                message: None,
                folder: None,
                command: None,
            });
            return;
        }
        match host.vcs_refs(50) {
            Ok(refs) => self.state.refs = Some(refs),
            Err(err) => self.state.problem = Some(problem_from_error(&err, Some(&document))),
        }
    }

    fn run_compare<H: Host + ?Sized>(&mut self, host: &mut H) {
        let Some(picked) = self.state.picked.clone() else {
            self.render(host);
            return;
        };
        if self.state.refs.is_none() {
            self.render(host);
            return;
        }
        self.state.busy = true;
        self.state.problem = None;
        self.render(host);

        let outcome = compare::run(host, &picked, None);
        self.state.busy = false;
        match outcome {
            Ok(done) => {
                self.state.done = Some(done);
                self.state.compared = Some(marks::label(&picked));
                host.set_setting("last-ref", Value::String(picked));
            }
            Err(failure) => {
                self.state.done = None;
                let doc = host.documents_get().ok().flatten();
                let mut prob = match failure.error {
                    Some(err) => problem_from_error(&err, doc.as_ref()),
                    None => ProblemInfo {
                        state: failure.state,
                        message: None,
                        folder: None,
                        command: None,
                    },
                };
                prob.state = failure.state;
                self.state.problem = Some(prob);
                let _ = host.marks_clear(None);
            }
        }
        self.render(host);
    }

    pub fn refresh<H: Host + ?Sized>(&mut self, host: &mut H) {
        self.load_refs(host);
        if self.state.done.is_some() || self.state.picked.is_some() {
            self.run_compare(host);
        } else {
            self.render(host);
        }
    }

    pub fn clear<H: Host + ?Sized>(&mut self, host: &mut H) {
        let _ = host.marks_clear(None);
        self.state.done = None;
        self.render(host);
    }

    fn choose(&mut self, value: Option<&Value>) -> bool {
        if let Some(s) = value.and_then(Value::as_str)
            && let Some(stripped) = s.strip_prefix("ref:")
        {
            self.state.picked = Some(stripped.to_owned());
            return true;
        }
        false
    }

    fn on_panel_event<H: Host + ?Sized>(&mut self, host: &mut H, data: &Value) {
        if let Some(panel_id) = data.get("panel").and_then(Value::as_str)
            && panel_id != panel::ID
            && !panel_id.ends_with(&format!("/{}", panel::ID))
        {
            return;
        }
        let kind = data.get("kind").and_then(Value::as_str).unwrap_or("");
        let widget = data.get("widget").and_then(Value::as_str).unwrap_or("");
        let value = data.get("value");

        match (widget, kind) {
            (_, "show") => {
                if self.state.refs.is_none() && self.state.problem.is_none() {
                    self.load_refs(host);
                }
                self.render(host);
            }
            ("search", "change") => {
                self.state.search = value.and_then(Value::as_str).unwrap_or("").to_owned();
                self.render(host);
            }
            ("search", "submit") => {
                let typed = value.and_then(Value::as_str).unwrap_or("").trim();
                if !typed.is_empty() {
                    self.state.picked = Some(typed.to_owned());
                    self.run_compare(host);
                }
            }
            ("refs", "select") => {
                if self.choose(value) {
                    self.render(host);
                }
            }
            ("refs", "activate") => {
                if self.choose(value) {
                    self.run_compare(host);
                }
            }
            ("compare", "click") => self.run_compare(host),
            ("refresh" | "reload", "click") => self.refresh(host),
            ("clear", "click") => self.clear(host),
            ("save", "click") => host.run_command("GLOBAL_SAVE_SUBS"),
            ("on-save", "change") => {
                self.state.on_save = value.and_then(Value::as_bool).unwrap_or(false);
                host.set_setting("refresh-on-save", Value::Bool(self.state.on_save));
            }
            ("changes", "select" | "activate") => {
                let line = value.and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                });
                if let Some(id) = line {
                    host.set_selection(&[id], id);
                }
            }
            _ => {}
        }
    }

    pub fn on_event<H: Host + ?Sized>(&mut self, host: &mut H, name: &str, data: &Value) {
        match name {
            "document.saved" => {
                if self
                    .state
                    .problem
                    .as_ref()
                    .is_some_and(|p| p.state == "no_path")
                {
                    self.refresh(host);
                } else if self.state.on_save && self.state.done.is_some() {
                    self.run_compare(host);
                }
            }
            "documents.changed" => {
                self.state.done = None;
                self.state.compared = None;
                self.state.search.clear();
                self.load_refs(host);
                self.render(host);
            }
            "panel.event" | "panel.click" | "panel:marks" => self.on_panel_event(host, data),
            _ => {}
        }
    }

    pub fn run_command<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        id: &str,
    ) -> Result<Value, String> {
        match id {
            "refresh" => {
                host.show_panel(panel::ID);
                self.refresh(host);
                Ok(Value::Null)
            }
            "clear" => {
                self.clear(host);
                Ok(Value::Null)
            }
            _ => Err("unknown command".to_owned()),
        }
    }
}

pub fn parse_document_meta(value: &Value) -> Option<DocumentMeta> {
    let obj = value.as_object()?;
    Some(DocumentMeta {
        document: obj.get("document")?.as_i64()?,
        title: obj
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        path: obj.get("path").and_then(Value::as_str).map(str::to_owned),
        format: obj
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        revision: obj.get("revision").and_then(Value::as_u64).unwrap_or(0),
    })
}

pub fn parse_api_line(value: &Value) -> Option<ass::Line> {
    let obj = value.as_object()?;
    Some(ass::Line {
        id: obj.get("id")?.as_i64()?,
        row: obj
            .get("row")
            .and_then(Value::as_u64)
            .and_then(|r| usize::try_from(r).ok())
            .unwrap_or(0),
        comment: obj.get("comment").and_then(Value::as_bool).unwrap_or(false),
        layer: obj.get("layer").and_then(Value::as_i64).unwrap_or(0),
        start: obj.get("start").and_then(Value::as_i64).unwrap_or(0),
        end: obj.get("end").and_then(Value::as_i64).unwrap_or(0),
        style: obj
            .get("style")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        actor: obj
            .get("actor")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        margin_l: obj.get("marginL").and_then(Value::as_i64).unwrap_or(0),
        margin_r: obj.get("marginR").and_then(Value::as_i64).unwrap_or(0),
        margin_v: obj.get("marginV").and_then(Value::as_i64).unwrap_or(0),
        effect: obj
            .get("effect")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        text: obj
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    })
}

pub fn parse_vcs_refs(value: &Value) -> VcsRefs {
    let branches = value
        .get("branches")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let obj = item.as_object()?;
                    Some(compare::VcsBranch {
                        name: obj.get("name")?.as_str()?.to_owned(),
                        commit: obj.get("commit")?.as_str()?.to_owned(),
                        current: obj.get("current").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let tags = value
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let obj = item.as_object()?;
                    Some(compare::VcsTag {
                        name: obj.get("name")?.as_str()?.to_owned(),
                        commit: obj.get("commit")?.as_str()?.to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let commits = value
        .get("commits")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let obj = item.as_object()?;
                    Some(compare::VcsCommit {
                        commit: obj.get("commit")?.as_str()?.to_owned(),
                        summary: obj
                            .get("summary")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        author: obj
                            .get("author")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        time: obj.get("time").and_then(Value::as_i64).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    VcsRefs {
        branches,
        tags,
        commits,
    }
}

pub fn parse_vcs_show(value: &Value) -> Option<VcsShow> {
    let obj = value.as_object()?;
    Some(VcsShow {
        commit: obj.get("commit")?.as_str()?.to_owned(),
        text: obj.get("text")?.as_str()?.to_owned(),
    })
}

pub fn marks_to_json(list: &[Mark]) -> Vec<Value> {
    list.iter()
        .map(|m| {
            hikari_plugin_api::json!({
                "line": m.line,
                "colour": m.colour,
                "tooltip": m.tooltip,
            })
        })
        .collect()
}

pub fn snapshot_from_parts(meta: DocumentMeta, lines: Vec<ass::Line>) -> DocumentSnapshot {
    DocumentSnapshot {
        document: meta.document,
        revision: meta.revision,
        format: meta.format,
        lines,
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::sync::Mutex;

    use hikari_plugin_api::{
        ApiError, HikariPlugin, InitContext, Value, call, events, i18n, json, serde_json, settings,
        ui,
    };

    use crate::compare::{
        CompareHost, DocumentMeta, DocumentSnapshot, HostError, VcsRefs, VcsShow,
    };
    use crate::marks::Mark;
    use crate::{
        Host, PluginController, marks_to_json, parse_api_line, parse_document_meta, parse_vcs_refs,
        parse_vcs_show, snapshot_from_parts,
    };

    const READ_PAGE_SIZE: usize = 5000;
    const MAX_READ_RETRIES: usize = 4;

    struct GlobalState {
        plugin_id: String,
        controller: PluginController,
    }

    static STATE: Mutex<Option<GlobalState>> = Mutex::new(None);

    fn map_api_err(err: ApiError) -> HostError {
        let data = err
            .data_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
        HostError {
            code: err.code,
            message: err.message,
            data,
        }
    }

    struct WasmHost {
        plugin_id: String,
    }

    impl CompareHost for WasmHost {
        fn translate(&self, key: &str, args: &[String]) -> String {
            i18n::t(key, args)
        }

        fn read_document(&mut self, document: Option<i64>) -> Result<DocumentSnapshot, HostError> {
            let meta_params = match document {
                Some(doc_id) => json!({ "document": doc_id }),
                None => json!({}),
            };
            let meta_val = call("documents.get", meta_params).map_err(map_api_err)?;
            let mut meta = parse_document_meta(&meta_val).ok_or_else(|| HostError {
                code: "invalid_response".to_owned(),
                message: "documents.get returned unexpected payload".to_owned(),
                data: None,
            })?;

            for _ in 0..MAX_READ_RETRIES {
                let mut offset = 0usize;
                let mut revision: Option<u64> = None;
                let mut all_lines = Vec::new();

                loop {
                    let page = call(
                        "lines.list",
                        json!({
                            "document": meta.document,
                            "offset": offset,
                            "limit": READ_PAGE_SIZE,
                        }),
                    )
                    .map_err(map_api_err)?;

                    let rev = page.get("revision").and_then(Value::as_u64).unwrap_or(0);
                    if let Some(expected) = revision {
                        if rev != expected {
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
                        if let Some(line) = parse_api_line(item) {
                            all_lines.push(line);
                        }
                    }

                    let total = page
                        .get("total")
                        .and_then(Value::as_u64)
                        .and_then(|t| usize::try_from(t).ok());
                    if count == 0
                        || total.is_some_and(|t| all_lines.len() >= t)
                        || count < READ_PAGE_SIZE
                    {
                        meta.revision = revision.unwrap_or(meta.revision);
                        return Ok(snapshot_from_parts(meta, all_lines));
                    }
                    offset += count;
                }
            }

            Err(HostError {
                code: "busy".to_owned(),
                message: "document kept changing while reading".to_owned(),
                data: None,
            })
        }

        fn vcs_show(
            &mut self,
            ref_name: &str,
            document: Option<i64>,
        ) -> Result<VcsShow, HostError> {
            let params = match document {
                Some(doc_id) => json!({ "ref": ref_name, "document": doc_id }),
                None => json!({ "ref": ref_name }),
            };
            let val = call("vcs.show", params).map_err(map_api_err)?;
            parse_vcs_show(&val).ok_or_else(|| HostError {
                code: "invalid_response".to_owned(),
                message: "vcs.show returned unexpected payload".to_owned(),
                data: None,
            })
        }

        fn marks_clear(&mut self, document: Option<i64>) -> Result<(), HostError> {
            let params = match document {
                Some(doc_id) => json!({ "document": doc_id }),
                None => json!({}),
            };
            call("marks.clear", params).map(|_| ()).map_err(map_api_err)
        }

        fn marks_set(&mut self, list: &[Mark], document: Option<i64>) -> Result<(), HostError> {
            let marks = marks_to_json(list);
            let params = match document {
                Some(doc_id) => json!({ "document": doc_id, "marks": marks }),
                None => json!({ "marks": marks }),
            };
            call("marks.set", params).map(|_| ()).map_err(map_api_err)
        }
    }

    impl Host for WasmHost {
        fn get_setting(&self, id: &str) -> Option<Value> {
            settings::get(id).and_then(|raw| serde_json::from_str(&raw).ok())
        }

        fn set_setting(&mut self, id: &str, value: Value) {
            let _ = settings::set(id, &value.to_string());
        }

        fn subscribe(&mut self, event: &str) -> Result<(), String> {
            events::subscribe(event)
        }

        fn render_panel(&mut self, panel_id: &str, tree: ui::WidgetTree) {
            let _ = ui::panel_render(panel_id, &tree);
        }

        fn show_panel(&mut self, panel_id: &str) {
            let dock_id = format!("plugin:{}/{panel_id}", self.plugin_id);
            let _ = call("panels.open", json!({ "panel": dock_id }));
        }

        fn documents_get(&mut self) -> Result<Option<DocumentMeta>, HostError> {
            let val = call("documents.get", json!({})).map_err(map_api_err)?;
            Ok(parse_document_meta(&val))
        }

        fn vcs_refs(&mut self, limit: u32) -> Result<VcsRefs, HostError> {
            let val = call("vcs.refs", json!({ "limit": limit })).map_err(map_api_err)?;
            Ok(parse_vcs_refs(&val))
        }

        fn run_command(&mut self, command: &str) {
            let _ = call("commands.run", json!({ "command": command }));
        }

        fn set_selection(&mut self, lines: &[i64], active: i64) {
            let _ = call(
                "selection.set",
                json!({ "selected": lines, "active": active }),
            );
        }
    }

    struct GitLineMarksPlugin;

    impl HikariPlugin for GitLineMarksPlugin {
        fn init(ctx: InitContext) -> Result<Vec<String>, String> {
            let initial_settings = serde_json::from_str::<Value>(&ctx.settings_json)
                .unwrap_or_else(|_| Value::Object(Default::default()));
            let mut controller = PluginController::new();
            let mut host = WasmHost {
                plugin_id: ctx.plugin_id.clone(),
            };
            let commands = controller.init(&mut host, &initial_settings)?;
            *STATE.lock().unwrap() = Some(GlobalState {
                plugin_id: ctx.plugin_id,
                controller,
            });
            Ok(commands)
        }

        fn run_command(id: &str, _args: Value, _context: Value) -> Result<Value, String> {
            let mut guard = STATE.lock().unwrap();
            let state = guard
                .as_mut()
                .ok_or_else(|| "plugin not initialized".to_owned())?;
            let mut host = WasmHost {
                plugin_id: state.plugin_id.clone(),
            };
            state.controller.run_command(&mut host, id)
        }

        fn on_event(name: &str, data: Value) -> Result<(), String> {
            let mut guard = STATE.lock().unwrap();
            let state = guard
                .as_mut()
                .ok_or_else(|| "plugin not initialized".to_owned())?;
            let mut host = WasmHost {
                plugin_id: state.plugin_id.clone(),
            };
            state.controller.on_event(&mut host, name, &data);
            Ok(())
        }
    }

    hikari_plugin_api::export_plugin!(GitLineMarksPlugin);
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap, HashSet};
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use hikari_plugin_api::ui::{WidgetKind, WidgetNode, WidgetTree};
    use hikari_plugin_api::{Value, json};

    use crate::ass::{self, Line};
    use crate::compare::{
        self, CompareDone, CompareHost, DocumentMeta, DocumentSnapshot, HostError, VcsBranch,
        VcsCommit, VcsRefs, VcsShow, VcsTag,
    };
    use crate::diff::{self, DiffResult, LineStatus};
    use crate::marks::{self, Entry, Mark};
    use crate::panel::{self, PanelState, ProblemInfo};
    use crate::{Host, PluginController};

    const HEADER: &str = concat!(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, ",
        "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, ",
        "MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text"
    );

    fn load_i18n() -> HashMap<String, String> {
        serde_json::from_str(include_str!("../i18n/en.json")).expect("valid i18n/en.json")
    }

    fn tr(strings: &HashMap<String, String>, key: &str, args: &[String]) -> String {
        let mut out = strings.get(key).cloned().unwrap_or_else(|| key.to_owned());
        for (idx, arg) in args.iter().enumerate() {
            out = out.replace(&format!("%{}", idx + 1), arg);
        }
        out
    }

    fn stamp(ms: i64) -> String {
        let cs = ms / 10;
        format!(
            "{}:{:02}:{:02}.{:02}",
            cs / 360_000,
            (cs / 6_000) % 60,
            (cs / 100) % 60,
            cs % 100
        )
    }

    fn make_line(start: i64, text: &str) -> Line {
        Line {
            id: 0,
            row: 0,
            comment: false,
            layer: 0,
            start,
            end: start + 2000,
            style: "Default".to_owned(),
            actor: String::new(),
            margin_l: 0,
            margin_r: 0,
            margin_v: 0,
            effect: String::new(),
            text: text.to_owned(),
        }
    }

    fn to_ass_file(lines: &[Line]) -> String {
        let mut out = vec![HEADER.to_owned()];
        for l in lines {
            out.push(format!(
                "{}: {},{},{},{},{},{},{},{},{},{}",
                if l.comment { "Comment" } else { "Dialogue" },
                l.layer,
                stamp(l.start),
                stamp(l.end),
                l.style,
                l.actor,
                l.margin_l,
                l.margin_r,
                l.margin_v,
                l.effect,
                l.text
            ));
        }
        out.join("\n") + "\n"
    }

    fn with_ids(mut lines: Vec<Line>) -> Vec<Line> {
        for (idx, l) in lines.iter_mut().enumerate() {
            l.id = 101 + idx as i64;
            l.row = idx + 1;
        }
        lines
    }

    fn base() -> Vec<Line> {
        vec![
            make_line(1000, "The lantern swings over the quiet pier."),
            make_line(4000, "Someone left the gate open again."),
            make_line(7000, "Mind the third step, it creaks."),
            make_line(10000, "We should have taken the early ferry."),
            make_line(13000, "The tide tables say otherwise."),
            make_line(16000, "Fine. Tomorrow, then."),
        ]
    }

    fn summary(result: &DiffResult, count: usize) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for j in 0..count {
            let mut entry = result.status.get(&j).map(|s| match s {
                LineStatus::Added => "added".to_owned(),
                LineStatus::Changed { fields, moved } => {
                    format!(
                        "changed:{}{}",
                        fields.join("+"),
                        if *moved { ":moved" } else { "" }
                    )
                }
            });
            if let Some(&removed) = result.removed_above.get(&j) {
                let tag = format!("removed{removed}");
                entry = Some(match entry {
                    Some(prev) => format!("{prev} {tag}"),
                    None => tag,
                });
            }
            if let Some(val) = entry {
                out.insert((j + 1).to_string(), val);
            }
        }
        if result.removed_below > 0 {
            out.insert("below".to_owned(), result.removed_below.to_string());
        }
        out
    }

    fn sample_refs() -> VcsRefs {
        VcsRefs {
            branches: vec![
                VcsBranch {
                    name: "typeset-pass".to_owned(),
                    commit: format!("77d0b13{}", "0".repeat(33)),
                    current: false,
                },
                VcsBranch {
                    name: "main".to_owned(),
                    commit: format!("a41c9e2{}", "0".repeat(33)),
                    current: true,
                },
            ],
            tags: vec![
                VcsTag {
                    name: "v1.0".to_owned(),
                    commit: format!("3f2a1c9{}", "0".repeat(33)),
                },
                VcsTag {
                    name: "tl-check".to_owned(),
                    commit: format!("9be4410{}", "0".repeat(33)),
                },
            ],
            commits: vec![
                VcsCommit {
                    commit: format!("a41c9e2{}", "0".repeat(33)),
                    summary: "Fix the ferry scene timing".to_owned(),
                    author: "Kai".to_owned(),
                    time: 1_794_560_400,
                },
                VcsCommit {
                    commit: format!("3f2a1c9{}", "0".repeat(33)),
                    summary: "First draft".to_owned(),
                    author: "Mira".to_owned(),
                    time: 1_760_227_200,
                },
            ],
        }
    }

    fn find_node<'a>(tree: &'a WidgetTree, id: &str) -> Option<&'a WidgetNode> {
        tree.nodes.iter().find(|n| n.id.as_deref() == Some(id))
    }

    fn collect_texts(tree: &WidgetTree) -> Vec<String> {
        let mut out = Vec::new();
        for n in &tree.nodes {
            match &n.kind {
                WidgetKind::Label(w) => out.push(w.text.clone()),
                WidgetKind::Button(w) => out.push(w.text.clone()),
                WidgetKind::Check(w) => out.push(w.text.clone()),
                WidgetKind::Progress(w) => {
                    if let Some(t) = &w.text {
                        out.push(t.clone());
                    }
                }
                WidgetKind::Group(w) => out.push(w.title.clone()),
                WidgetKind::Empty(w) => out.push(w.text.clone()),
                _ => {}
            }
        }
        out
    }

    fn validate_widget_tree(tree: &WidgetTree) -> Result<(), String> {
        if tree.nodes.is_empty() {
            return Err("empty widget tree".to_owned());
        }
        let root = tree.root as usize;
        if root >= tree.nodes.len() {
            return Err(format!("invalid root {root}"));
        }
        let mut seen_ids = HashSet::new();
        let mut visited = vec![false; tree.nodes.len()];
        let mut stack = vec![(root, 1usize)];
        while let Some((idx, depth)) = stack.pop() {
            if depth > 24 {
                return Err(format!("depth {depth} exceeds 24"));
            }
            if visited[idx] {
                return Err(format!("cycle at {idx}"));
            }
            visited[idx] = true;
            let n = &tree.nodes[idx];
            if let Some(id) = &n.id
                && !id.is_empty()
                && !seen_ids.insert(id.as_str())
            {
                return Err(format!("duplicate id {id}"));
            }
            match &n.kind {
                WidgetKind::Row(children) | WidgetKind::Column(children) => {
                    for &c in children {
                        if (c as usize) >= tree.nodes.len() {
                            return Err(format!("child {c} out of bounds"));
                        }
                        stack.push((c as usize, depth + 1));
                    }
                }
                WidgetKind::Group(g) => {
                    for &c in &g.children {
                        if (c as usize) >= tree.nodes.len() {
                            return Err(format!("group child {c} out of bounds"));
                        }
                        stack.push((c as usize, depth + 1));
                    }
                }
                WidgetKind::Tree(tw) => {
                    let mut row_ids = HashSet::new();
                    for (r_idx, row) in tw.rows.iter().enumerate() {
                        if !row_ids.insert(row.id.as_str()) {
                            return Err(format!("duplicate tree row id {}", row.id));
                        }
                        if let Some(parent) = row.parent
                            && (parent as usize) >= r_idx
                        {
                            return Err(format!("invalid tree parent {parent} at {r_idx}"));
                        }
                    }
                }
                WidgetKind::List(lw) => {
                    let mut row_ids = HashSet::new();
                    for row in &lw.rows {
                        if !row_ids.insert(row.id.as_str()) {
                            return Err(format!("duplicate list row id {}", row.id));
                        }
                    }
                }
                WidgetKind::Canvas(cw) if cw.name.is_empty() => {
                    return Err("canvas missing accessible name".to_owned());
                }
                _ => {}
            }
        }
        let reachable = visited.iter().filter(|&&v| v).count();
        if reachable != tree.nodes.len() {
            return Err(format!(
                "only {reachable} of {} nodes reachable",
                tree.nodes.len()
            ));
        }
        Ok(())
    }

    #[test]
    fn ass_reads_dialogue_and_comment_events_with_fields() {
        let lines = ass::parse_lines(
            "\u{FEFF}[Script Info]\r\nTitle: x\r\n\r\n[Events]\r\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
             Dialogue: 2,0:00:01.50,0:01:02.07,Sign,Mira,1,2,3,fx,Hello, world {\\i1}again\r\n\
             Comment: 0,1:00:00.00,1:00:00.10,Default,,0,0,0,,note\r\n",
        )
        .expect("ass events");
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            Line {
                id: 0,
                row: 0,
                comment: false,
                layer: 2,
                start: 1500,
                end: 62_070,
                style: "Sign".to_owned(),
                actor: "Mira".to_owned(),
                margin_l: 1,
                margin_r: 2,
                margin_v: 3,
                effect: "fx".to_owned(),
                text: "Hello, world {\\i1}again".to_owned(),
            }
        );
        assert!(lines[1].comment);
        assert_eq!(lines[1].start, 3_600_000);
    }

    #[test]
    fn ass_follows_format_order_and_ssa_marked_field() {
        let lines = ass::parse_lines(
            "[Events]\nFormat: Marked, Start, End, Name, Style, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: Marked=0,0:00:00.00,0:00:01.00,Kai,Main,0,0,0,,Hi\n",
        )
        .expect("ssa events");
        assert_eq!(lines[0].style, "Main");
        assert_eq!(lines[0].actor, "Kai");
        assert_eq!(lines[0].layer, 0);
    }

    #[test]
    fn ass_without_events_is_not_ass() {
        assert_eq!(
            ass::parse_lines("1\n00:00:01,000 --> 00:00:02,000\nHello\n"),
            None
        );
    }

    #[test]
    fn ass_events_section_with_no_lines_is_empty() {
        let lines = ass::parse_lines(
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        )
        .expect("empty events");
        assert!(lines.is_empty());
    }

    #[test]
    fn diff_same_lines_give_nothing() {
        let r = diff::compare(&base(), &with_ids(base()));
        assert!(summary(&r, 6).is_empty());
        assert_eq!((r.added, r.changed, r.removed), (0, 0, 0));
    }

    #[test]
    fn diff_inserted_line_is_added() {
        let mut new = base();
        new.insert(2, make_line(5500, "A gull lands on the railing."));
        let got = summary(&diff::compare(&base(), &new), new.len());
        assert_eq!(got, BTreeMap::from([("3".to_owned(), "added".to_owned())]));
    }

    #[test]
    fn diff_edited_text_is_changed() {
        let mut new = base();
        new[1].text = "Somebody left the gate open again.".to_owned();
        let got = summary(&diff::compare(&base(), &new), new.len());
        assert_eq!(
            got,
            BTreeMap::from([("2".to_owned(), "changed:text".to_owned())])
        );
    }

    #[test]
    fn diff_line_replaced_in_place_is_changed() {
        let mut new = base();
        new[3] = make_line(10000, "Completely different words here.");
        let got = summary(&diff::compare(&base(), &new), new.len());
        assert_eq!(
            got,
            BTreeMap::from([("4".to_owned(), "changed:text".to_owned())])
        );
    }

    #[test]
    fn diff_retimed_file_is_changed_in_time_only() {
        let mut new = base();
        for l in &mut new {
            l.start += 120;
            l.end += 120;
        }
        let r = diff::compare(&base(), &new);
        let expected: BTreeMap<String, String> = (1..=6)
            .map(|j| (j.to_string(), "changed:time".to_owned()))
            .collect();
        assert_eq!(summary(&r, 6), expected);
        assert_eq!((r.added, r.removed), (0, 0));
    }

    #[test]
    fn diff_moved_line_is_changed_and_moved() {
        let mut new = base();
        let moved = new.remove(1);
        new.insert(4, moved);
        let r = diff::compare(&base(), &new);
        assert_eq!(
            summary(&r, new.len()),
            BTreeMap::from([("5".to_owned(), "changed::moved".to_owned())])
        );
        assert_eq!((r.added, r.removed), (0, 0));
    }

    #[test]
    fn diff_moved_and_retimed_line_names_time() {
        let mut new = base();
        let mut moved = new.remove(0);
        moved.start = 17000;
        moved.end = 18000;
        new.push(moved);
        let got = summary(&diff::compare(&base(), &new), new.len());
        assert_eq!(
            got,
            BTreeMap::from([("6".to_owned(), "changed:time:moved".to_owned())])
        );
    }

    #[test]
    fn diff_two_swapped_lines_are_one_move() {
        let mut new = base();
        new.swap(2, 3);
        let r = diff::compare(&base(), &new);
        assert_eq!(r.changed, 1);
        assert_eq!((r.added, r.removed), (0, 0));
    }

    #[test]
    fn diff_all_fields_count_as_changes() {
        let mut new = base();
        new[0].style = "Sign".to_owned();
        new[1].actor = "Mira".to_owned();
        new[2].layer = 1;
        new[3].margin_v = 40;
        new[4].effect = "karaoke".to_owned();
        new[5].comment = true;
        let expected = BTreeMap::from([
            ("1".to_owned(), "changed:style".to_owned()),
            ("2".to_owned(), "changed:actor".to_owned()),
            ("3".to_owned(), "changed:layer".to_owned()),
            ("4".to_owned(), "changed:margins".to_owned()),
            ("5".to_owned(), "changed:effect".to_owned()),
            ("6".to_owned(), "changed:comment".to_owned()),
        ]);
        assert_eq!(summary(&diff::compare(&base(), &new), 6), expected);
    }

    #[test]
    fn diff_removed_line_marks_next_line() {
        let mut new = base();
        new.remove(2);
        let r = diff::compare(&base(), &new);
        assert_eq!(
            summary(&r, new.len()),
            BTreeMap::from([("3".to_owned(), "removed1".to_owned())])
        );
        assert_eq!(r.removed, 1);
    }

    #[test]
    fn diff_removed_lines_at_start_and_end() {
        let mut new = base();
        new.remove(5);
        new.remove(0);
        let got = summary(&diff::compare(&base(), &new), new.len());
        assert_eq!(
            got,
            BTreeMap::from([
                ("1".to_owned(), "removed1".to_owned()),
                ("below".to_owned(), "1".to_owned()),
            ])
        );
    }

    #[test]
    fn diff_two_removed_lines_in_a_row_count_once_on_next_line() {
        let mut new = base();
        new.remove(2);
        new.remove(2);
        let got = summary(&diff::compare(&base(), &new), new.len());
        assert_eq!(
            got,
            BTreeMap::from([("3".to_owned(), "removed2".to_owned())])
        );
    }

    #[test]
    fn diff_removed_line_before_changed_one_marks_both() {
        let mut new = base();
        new.remove(2);
        new[2].text = "We should have taken the late ferry.".to_owned();
        let got = summary(&diff::compare(&base(), &new), new.len());
        assert_eq!(
            got,
            BTreeMap::from([("3".to_owned(), "changed:text removed1".to_owned())])
        );
    }

    #[test]
    fn diff_one_more_copy_of_repeated_line_is_one_added() {
        let old = vec![
            make_line(1000, "♪"),
            make_line(1000, "♪"),
            make_line(3000, "Lalala"),
        ];
        let new = vec![
            make_line(1000, "♪"),
            make_line(1000, "♪"),
            make_line(1000, "♪"),
            make_line(3000, "Lalala"),
        ];
        let r = diff::compare(&old, &new);
        assert_eq!((r.added, r.changed, r.removed), (1, 0, 0));
    }

    #[test]
    fn diff_common_text_far_away_not_taken_for_move() {
        let old = vec![
            make_line(1000, "Yes."),
            make_line(2000, "One"),
            make_line(3000, "Two"),
            make_line(4000, "Three"),
        ];
        let new = vec![
            make_line(2000, "One"),
            make_line(3000, "Two"),
            make_line(4000, "Three"),
            make_line(9000, "Yes."),
            make_line(9500, "Yes."),
        ];
        let r = diff::compare(&old, &new);
        assert!(r.removed + r.added + r.changed > 0);
        assert!(r.changed <= 1);
    }

    #[test]
    fn diff_empty_document_only_removes() {
        let r = diff::compare(&base(), &[]);
        assert_eq!((r.removed, r.removed_below), (6, 6));
    }

    #[test]
    fn diff_empty_ref_adds_everything() {
        assert_eq!(diff::compare(&[], &base()).added, 6);
    }

    #[test]
    fn marks_colours_and_tooltips() {
        let strings = load_i18n();
        let mut new = base();
        new[1].text = "Somebody left the gate open again.".to_owned();
        new.insert(3, make_line(8500, "A gull lands on the railing."));
        new.remove(5);
        let new = with_ids(new);
        let list = marks::build(&diff::compare(&base(), &new), &new, "v1.0", |k, a| {
            tr(&strings, k, a)
        });
        assert_eq!(
            list,
            vec![
                Mark {
                    line: 102,
                    colour: "warning",
                    tooltip: "Changed since v1.0: text".to_owned(),
                },
                Mark {
                    line: 104,
                    colour: "success",
                    tooltip: "Added since v1.0".to_owned(),
                },
                Mark {
                    line: 106,
                    colour: "danger",
                    tooltip: "1 Line removed above since v1.0".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn marks_removed_above_changed_and_below_last() {
        let strings = load_i18n();
        let mut new = base();
        new.remove(2);
        new[2].start = 10_100;
        new.pop();
        let new = with_ids(new);
        let list = marks::build(&diff::compare(&base(), &new), &new, "main", |k, a| {
            tr(&strings, k, a)
        });
        assert_eq!(
            list,
            vec![
                Mark {
                    line: 103,
                    colour: "danger",
                    tooltip: "Changed since main: time; 1 Line removed above".to_owned(),
                },
                Mark {
                    line: 104,
                    colour: "danger",
                    tooltip: "1 Line removed below since main".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn marks_moved_line_long_commit_and_long_ref() {
        let strings = load_i18n();
        let mut new = base();
        new.swap(0, 1);
        let new = with_ids(new);
        let list = marks::build(
            &diff::compare(&base(), &new),
            &new,
            "0123456789abcdef0123456789abcdef01234567",
            |k, a| tr(&strings, k, a),
        );
        assert!(list[0].tooltip.contains("since 0123456"));
        assert!(marks::label(&"release/".repeat(10)).len() <= 42);
        assert_eq!(marks::label("HEAD~2"), "HEAD~2");
    }

    #[test]
    fn marks_every_tooltip_fits_200_bytes_on_utf8_boundary() {
        let strings = load_i18n();
        let long = "ü".repeat(300);
        let status = DiffResult {
            status: HashMap::from([(
                0,
                LineStatus::Changed {
                    fields: diff::FIELDS.to_vec(),
                    moved: true,
                },
            )]),
            removed_above: HashMap::from([(0, 9)]),
            removed_below: 4,
            added: 0,
            changed: 1,
            removed: 13,
        };
        let list = marks::build(
            &status,
            &with_ids(vec![make_line(0, "x")]),
            &long,
            |k, a| format!("{}{long}", tr(&strings, k, a)),
        );
        assert!(list[0].tooltip.len() <= 200);
        assert!(std::str::from_utf8(list[0].tooltip.as_bytes()).is_ok());
    }

    #[test]
    fn marks_panel_list_names_change_without_ref() {
        let strings = load_i18n();
        let mut new = base();
        new.remove(2);
        new[2].text = "We should have taken the late ferry.".to_owned();
        new[0].start = 1100;
        let new = with_ids(new);
        let entries = marks::entries(&diff::compare(&base(), &new), &new, |k, a| {
            tr(&strings, k, a)
        });
        assert_eq!(
            entries,
            vec![
                Entry {
                    line: 101,
                    row: 1,
                    colour: "warning",
                    text: "Changed: time".to_owned(),
                },
                Entry {
                    line: 103,
                    row: 3,
                    colour: "danger",
                    text: "Changed: text; 1 Line removed above".to_owned(),
                },
            ]
        );
    }

    struct TempRepo {
        dir: PathBuf,
    }

    static REPO_COUNTER: AtomicUsize = AtomicUsize::new(0);

    impl TempRepo {
        fn create() -> Self {
            let n = REPO_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("git-line-marks-test-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp repo dir");
            let repo = Self { dir };
            repo.git(&["init", "-q"]);
            repo
        }

        fn git(&self, args: &[&str]) -> String {
            let output = Command::new("git")
                .arg("-C")
                .arg(&self.dir)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "init.defaultBranch=master",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "tag.gpgsign=false",
                ])
                .args(args)
                .output()
                .expect("run git");
            assert!(
                output.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).expect("utf8 git stdout")
        }

        fn write(&self, path: &str, text: &str) {
            std::fs::write(self.dir.join(path), text).expect("write file");
        }

        fn read(&self, path: &str) -> String {
            std::fs::read_to_string(self.dir.join(path)).expect("read file")
        }

        fn commit_all(&self, message: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
        }

        fn commit(&self, ref_name: &str) -> String {
            self.git(&[
                "rev-parse",
                "--verify",
                "-q",
                &format!("{ref_name}^{{commit}}"),
            ])
            .trim()
            .to_owned()
        }

        fn show(&self, ref_name: &str, path: &str) -> Result<String, HostError> {
            let rev = Command::new("git")
                .arg("-C")
                .arg(&self.dir)
                .args([
                    "rev-parse",
                    "--verify",
                    "-q",
                    &format!("{ref_name}^{{commit}}"),
                ])
                .output()
                .expect("git rev-parse");
            if !rev.status.success() {
                return Err(HostError {
                    code: "not_found".to_owned(),
                    message: "no such ref".to_owned(),
                    data: Some(json!({ "reason": "no_ref" })),
                });
            }
            let out = Command::new("git")
                .arg("-C")
                .arg(&self.dir)
                .args(["show", &format!("{ref_name}:{path}")])
                .output()
                .expect("git show");
            if !out.status.success() {
                return Err(HostError {
                    code: "not_found".to_owned(),
                    message: "not in that ref".to_owned(),
                    data: Some(json!({ "reason": "no_file" })),
                });
            }
            Ok(String::from_utf8(out.stdout).expect("utf8 show"))
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            if self
                .dir
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with("git-line-marks-test-"))
            {
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }
    }

    struct RepoHost<'a, F> {
        repo: &'a TempRepo,
        path: &'a str,
        current: F,
        strings: HashMap<String, String>,
        set: Vec<Mark>,
        cleared: usize,
    }

    impl<F> CompareHost for RepoHost<'_, F>
    where
        F: Fn() -> String,
    {
        fn translate(&self, key: &str, args: &[String]) -> String {
            tr(&self.strings, key, args)
        }

        fn read_document(&mut self, _document: Option<i64>) -> Result<DocumentSnapshot, HostError> {
            let lines = ass::parse_lines(&(self.current)()).unwrap_or_default();
            Ok(DocumentSnapshot {
                document: 1,
                revision: 7,
                format: "ass".to_owned(),
                lines: with_ids(lines),
            })
        }

        fn vcs_show(
            &mut self,
            ref_name: &str,
            _document: Option<i64>,
        ) -> Result<VcsShow, HostError> {
            let text = self.repo.show(ref_name, self.path)?;
            Ok(VcsShow {
                commit: self.repo.commit(ref_name),
                text,
            })
        }

        fn marks_clear(&mut self, _document: Option<i64>) -> Result<(), HostError> {
            self.cleared += 1;
            self.set.clear();
            Ok(())
        }

        fn marks_set(&mut self, list: &[Mark], _document: Option<i64>) -> Result<(), HostError> {
            self.set = list.to_vec();
            Ok(())
        }
    }

    #[test]
    fn git_marks_against_tag_branch_and_head_in_generated_repository() {
        assert!(
            Command::new("git").arg("--version").output().is_ok(),
            "git must be available on PATH"
        );
        let repo = TempRepo::create();
        let path = "ep01.ass";
        repo.write(path, &to_ass_file(&base()));
        repo.commit_all("First draft");
        repo.git(&["tag", "v1"]);

        let mut edited = base();
        edited[1].text = "Somebody left the gate open again.".to_owned();
        edited[2].start = 7250;
        edited[2].end = 9250;
        let moved = edited.remove(4);
        edited.insert(0, moved);
        edited.insert(3, make_line(8000, "A gull lands on the railing."));
        edited.pop();
        repo.write(path, &to_ass_file(&edited));

        let mut host = RepoHost {
            repo: &repo,
            path,
            current: || repo.read(path),
            strings: load_i18n(),
            set: Vec::new(),
            cleared: 0,
        };

        let done = compare::run(&mut host, "v1", None).expect("compare v1");
        assert_eq!(
            (done.result.added, done.result.changed, done.result.removed),
            (1, 3, 1)
        );
        let got: BTreeMap<i64, String> = host
            .set
            .iter()
            .map(|m| (m.line - 100, format!("{} {}", m.colour, m.tooltip)))
            .collect();
        assert_eq!(
            got,
            BTreeMap::from([
                (1, "warning Moved since v1".to_owned()),
                (3, "warning Changed since v1: text".to_owned()),
                (4, "success Added since v1".to_owned()),
                (5, "warning Changed since v1: time".to_owned()),
                (6, "danger 1 Line removed below since v1".to_owned()),
            ])
        );

        repo.commit_all("Second draft");
        let again = compare::run(&mut host, "HEAD", None).expect("compare HEAD");
        assert!(again.marks.is_empty());
        assert_eq!(host.cleared, 2);

        repo.git(&["branch", "first-draft", "v1"]);
        repo.git(&["checkout", "-q", "-b", "retime", "v1"]);
        let mut retimed = base();
        for l in &mut retimed {
            l.start += 40;
            l.end += 40;
        }
        repo.write(path, &to_ass_file(&retimed));
        let all = compare::run(&mut host, "first-draft", None).expect("compare first-draft");
        assert_eq!(all.result.changed, 6);
    }

    #[test]
    fn git_missing_ref_and_file_not_at_ref() {
        let repo = TempRepo::create();
        repo.write("a.ass", &to_ass_file(&base()));
        repo.commit_all("First");

        let mut host_b = RepoHost {
            repo: &repo,
            path: "b.ass",
            current: || to_ass_file(&base()),
            strings: load_i18n(),
            set: Vec::new(),
            cleared: 0,
        };
        let err = compare::run(&mut host_b, "HEAD", None).unwrap_err();
        assert_eq!(err.state, "no_file");

        let mut host_a = RepoHost {
            repo: &repo,
            path: "a.ass",
            current: || to_ass_file(&base()),
            strings: load_i18n(),
            set: Vec::new(),
            cleared: 0,
        };
        let err = compare::run(&mut host_a, "v9", None).unwrap_err();
        assert_eq!(err.state, "no_ref");
    }

    #[test]
    fn compare_api_error_reasons_name_state() {
        for reason in [
            "no_git",
            "no_repository",
            "unsafe_repository",
            "no_path",
            "no_file",
            "no_ref",
        ] {
            let err = HostError {
                code: "x".to_owned(),
                message: String::new(),
                data: Some(json!({ "reason": reason })),
            };
            assert_eq!(compare::problem(Some(&err)), reason);
        }
        assert_eq!(
            compare::problem(Some(&HostError {
                code: "not_granted".to_owned(),
                message: "no".to_owned(),
                data: None,
            })),
            "not_granted"
        );
        assert_eq!(
            compare::problem(Some(&HostError {
                code: "unavailable".to_owned(),
                message: String::new(),
                data: Some(json!({ "reason": "something new" })),
            })),
            "failed"
        );
        assert_eq!(compare::problem(None), "failed");
    }

    struct StubCompareHost {
        format: String,
        show_text: String,
        strings: HashMap<String, String>,
    }

    impl CompareHost for StubCompareHost {
        fn translate(&self, key: &str, args: &[String]) -> String {
            tr(&self.strings, key, args)
        }

        fn read_document(&mut self, _document: Option<i64>) -> Result<DocumentSnapshot, HostError> {
            Ok(DocumentSnapshot {
                document: 1,
                revision: 1,
                format: self.format.clone(),
                lines: Vec::new(),
            })
        }

        fn vcs_show(
            &mut self,
            _ref_name: &str,
            _document: Option<i64>,
        ) -> Result<VcsShow, HostError> {
            Ok(VcsShow {
                commit: "1234567".to_owned(),
                text: self.show_text.clone(),
            })
        }

        fn marks_clear(&mut self, _document: Option<i64>) -> Result<(), HostError> {
            Ok(())
        }

        fn marks_set(&mut self, _list: &[Mark], _document: Option<i64>) -> Result<(), HostError> {
            Ok(())
        }
    }

    #[test]
    fn compare_srt_at_ref_and_srt_document_are_not_ass() {
        let mut host = StubCompareHost {
            format: "ass".to_owned(),
            show_text: "1\n00:00:01,000 --> 00:00:02,000\nHi\n".to_owned(),
            strings: load_i18n(),
        };
        assert_eq!(
            compare::run(&mut host, "HEAD", None).unwrap_err().state,
            "not_ass_at_ref"
        );
        host.format = "srt".to_owned();
        assert_eq!(
            compare::run(&mut host, "HEAD", None).unwrap_err().state,
            "not_ass"
        );
    }

    #[test]
    fn panel_dates_without_os_date() {
        assert_eq!(panel::civil(0), (1970, 1, 1));
        assert_eq!(panel::civil(951_782_400), (2000, 2, 29));
        assert_eq!(
            panel::date(1_760_227_200, Some(1_794_560_400)),
            "12 Oct 2025"
        );
        assert_eq!(panel::date(1_794_560_400, Some(1_794_560_400)), "13 Nov");
    }

    #[test]
    fn panel_picker_puts_current_branch_first_and_collapses_commits() {
        let strings = load_i18n();
        let refs = sample_refs();
        let (rows, selected) = panel::refs_tree(&refs, "", Some("v1.0"), |k, a| tr(&strings, k, a));
        assert_eq!(rows[0].title, "Branches");
        assert_eq!(rows[0].children[0].text, "main");
        assert_eq!(rows[0].children[0].detail, "current · a41c9e2 · 13 Nov");
        assert_eq!(rows[1].children[0].detail, "3f2a1c9 · 12 Oct 2025");
        assert_eq!(rows[2].title, "Recent commits (2)");
        assert!(!rows[2].expanded);
        assert_eq!(selected.as_deref(), Some("ref:v1.0"));
    }

    #[test]
    fn panel_search_matches_names_summaries_and_short_hashes_and_opens_commits() {
        let strings = load_i18n();
        let refs = sample_refs();
        let (rows, _) = panel::refs_tree(&refs, "FERRY", None, |k, a| tr(&strings, k, a));
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].children[0].id,
            format!("ref:{}", refs.commits[0].commit)
        );
        assert!(rows[0].expanded);

        let (rows, _) = panel::refs_tree(&refs, "9be44", None, |k, a| tr(&strings, k, a));
        assert_eq!(rows[0].children[0].text, "tl-check");
    }

    #[test]
    fn panel_nothing_matching_offers_typed_text() {
        let strings = load_i18n();
        let state = PanelState {
            title: Some("ep01.ass".to_owned()),
            refs: Some(sample_refs()),
            search: "HEAD~2".to_owned(),
            on_save: true,
            ..PanelState::default()
        };
        let tree = panel::build_tree(&state, |k, a| tr(&strings, k, a));
        assert!(find_node(&tree, "refs").is_none());
        let all = collect_texts(&tree).join("|");
        assert!(all.contains("Press Enter to compare with it as typed"));
    }

    #[test]
    fn panel_compare_waits_for_pick() {
        let strings = load_i18n();
        let s1 = PanelState {
            title: Some("a.ass".to_owned()),
            refs: Some(sample_refs()),
            on_save: true,
            ..PanelState::default()
        };
        let t1 = panel::build_tree(&s1, |k, a| tr(&strings, k, a));
        assert!(find_node(&t1, "compare").unwrap().disabled);

        let s2 = PanelState {
            picked: Some("main".to_owned()),
            ..s1
        };
        let t2 = panel::build_tree(&s2, |k, a| tr(&strings, k, a));
        assert!(!find_node(&t2, "compare").unwrap().disabled);
    }

    #[test]
    fn panel_each_problem_says_what_helps() {
        let strings = load_i18n();
        let build = |state: &'static str, folder: Option<&str>, command: Option<&str>| {
            let ps = PanelState {
                title: Some("ep01.ass".to_owned()),
                ref_name: Some("v0.9".to_owned()),
                problem: Some(ProblemInfo {
                    state,
                    message: None,
                    folder: folder.map(str::to_owned),
                    command: command.map(str::to_owned),
                }),
                on_save: true,
                ..PanelState::default()
            };
            panel::build_tree(&ps, |k, a| tr(&strings, k, a))
        };

        let unsafe_tree = build(
            "unsafe_repository",
            Some("/srv/subs"),
            Some("git config --global --add safe.directory /srv/subs"),
        );
        match &find_node(&unsafe_tree, "safe-command").unwrap().kind {
            WidgetKind::Text(tw) => {
                assert_eq!(
                    tw.value,
                    "git config --global --add safe.directory /srv/subs"
                );
                assert_eq!(tw.multiline_rows, Some(2));
            }
            other => panic!("expected Text widget, got {other:?}"),
        }
        assert!(find_node(&unsafe_tree, "reload").is_some());
        assert!(find_node(&build("no_path", None, None), "save").is_some());
        assert!(find_node(&build("no_git", None, None), "reload").is_some());

        for state in [
            "no_git",
            "no_repository",
            "unsafe_repository",
            "no_path",
            "no_file",
            "no_ref",
            "not_ass",
            "not_ass_at_ref",
            "timed_out",
            "too_large",
            "not_text",
            "not_granted",
            "failed",
        ] {
            for text in collect_texts(&build(state, None, None)) {
                assert!(
                    !text.contains("problem."),
                    "{state} missing translation: {text}"
                );
            }
        }
    }

    #[test]
    fn panel_picker_stays_for_file_not_at_ref() {
        let strings = load_i18n();
        let state = PanelState {
            title: Some("ep01.ass".to_owned()),
            refs: Some(sample_refs()),
            picked: Some("v0.9".to_owned()),
            problem: Some(ProblemInfo {
                state: "no_file",
                message: None,
                folder: None,
                command: None,
            }),
            on_save: true,
            ..PanelState::default()
        };
        let tree = panel::build_tree(&state, |k, a| tr(&strings, k, a));
        assert!(find_node(&tree, "refs").is_some());
        let all = collect_texts(&tree).join("|");
        assert!(all.contains("ep01.ass isn’t in"));
    }

    #[test]
    fn panel_result_lists_each_marked_line() {
        let strings = load_i18n();
        let mut new = base();
        new[1].text = "Somebody left the gate open again.".to_owned();
        let new = with_ids(new);
        let result = diff::compare(&base(), &new);
        let entries = marks::entries(&result, &new, |k, a| tr(&strings, k, a));
        let mark_list = marks::build(&result, &new, "v1.0", |k, a| tr(&strings, k, a));
        let refs = sample_refs();
        let found = entries.len();
        let state = PanelState {
            title: Some("ep01.ass".to_owned()),
            refs: Some(refs.clone()),
            picked: Some("v1.0".to_owned()),
            compared: Some("v1.0".to_owned()),
            on_save: true,
            done: Some(CompareDone {
                result,
                marks: mark_list,
                found,
                entries,
                commit: refs.tags[0].commit.clone(),
                document: 1,
                revision: 1,
            }),
            ..PanelState::default()
        };
        let tree = panel::build_tree(&state, |k, a| tr(&strings, k, a));
        match &find_node(&tree, "changes").unwrap().kind {
            WidgetKind::List(lw) => {
                assert_eq!(lw.rows.len(), 1);
                assert_eq!(lw.rows[0].id, "102");
                assert_eq!(lw.rows[0].text, "Line 2");
                assert_eq!(lw.rows[0].detail.as_deref(), Some("Changed: text"));
            }
            other => panic!("expected List widget, got {other:?}"),
        }
        let all = collect_texts(&tree).join("|");
        assert!(all.contains("Compared with v1.0"));
        assert!(all.contains("3f2a1c9 · Lines marked: 1"));
    }

    #[test]
    fn panel_every_states_tree_keeps_host_widget_rules() {
        let strings = load_i18n();
        let mut new = base();
        new[1].text = "Somebody left the gate open again.".to_owned();
        let new = with_ids(new);
        let result = diff::compare(&base(), &new);
        let entries = marks::entries(&result, &new, |k, a| tr(&strings, k, a));
        let mark_list = marks::build(&result, &new, "v1.0", |k, a| tr(&strings, k, a));
        let refs = sample_refs();

        let mut states = vec![
            PanelState {
                title: Some("ep01.ass".to_owned()),
                on_save: true,
                ..PanelState::default()
            },
            PanelState {
                title: Some("ep01.ass".to_owned()),
                refs: Some(refs.clone()),
                on_save: true,
                ..PanelState::default()
            },
            PanelState {
                title: Some("ep01.ass".to_owned()),
                refs: Some(refs.clone()),
                picked: Some("v1.0".to_owned()),
                busy: true,
                on_save: true,
                ..PanelState::default()
            },
            PanelState {
                title: Some("ep01.ass".to_owned()),
                refs: Some(refs.clone()),
                search: "HEAD~2".to_owned(),
                on_save: true,
                ..PanelState::default()
            },
            PanelState {
                title: Some("ep01.ass".to_owned()),
                refs: Some(refs.clone()),
                picked: Some("v1.0".to_owned()),
                compared: Some("v1.0".to_owned()),
                on_save: true,
                done: Some(CompareDone {
                    result: result.clone(),
                    found: entries.len() + 5,
                    marks: mark_list,
                    entries,
                    commit: refs.tags[0].commit.clone(),
                    document: 1,
                    revision: 1,
                }),
                ..PanelState::default()
            },
            PanelState {
                title: Some("ep01.ass".to_owned()),
                refs: Some(refs.clone()),
                picked: Some("v1.0".to_owned()),
                compared: Some("v1.0".to_owned()),
                on_save: true,
                done: Some(CompareDone {
                    result,
                    found: 0,
                    marks: Vec::new(),
                    entries: Vec::new(),
                    commit: refs.tags[0].commit.clone(),
                    document: 1,
                    revision: 1,
                }),
                ..PanelState::default()
            },
        ];

        for problem_state in [
            "no_git",
            "no_repository",
            "no_path",
            "no_file",
            "not_ass",
            "timed_out",
            "failed",
        ] {
            states.push(PanelState {
                title: Some("ep01.ass".to_owned()),
                refs: Some(refs.clone()),
                picked: Some("v0.9".to_owned()),
                on_save: true,
                problem: Some(ProblemInfo {
                    state: problem_state,
                    message: None,
                    folder: None,
                    command: None,
                }),
                ..PanelState::default()
            });
        }
        states.push(PanelState {
            title: Some("ep01.ass".to_owned()),
            on_save: true,
            problem: Some(ProblemInfo {
                state: "unsafe_repository",
                message: None,
                folder: Some("/srv".to_owned()),
                command: Some("git config --global --add safe.directory /srv".to_owned()),
            }),
            ..PanelState::default()
        });

        for (idx, state) in states.iter().enumerate() {
            let tree = panel::build_tree(state, |k, a| tr(&strings, k, a));
            validate_widget_tree(&tree)
                .unwrap_or_else(|e| panic!("state {idx} failed widget rules: {e}"));
        }
    }

    #[test]
    fn timing_5000_lines() {
        let strings = load_i18n();
        let old: Vec<Line> = (1..=5000)
            .map(|n| {
                let mut l = make_line(
                    n * 1500,
                    &format!(
                        "Line {n} says something {{\\i1}}about the harbour{}",
                        if n % 7 == 0 { "." } else { "!" }
                    ),
                );
                l.actor = if n % 3 == 0 { "Mira" } else { "Kai" }.to_owned();
                l
            })
            .collect();

        let mut edits = old.clone();
        for n in (49..5000).step_by(97) {
            edits[n].text.push_str(" Edited.");
        }
        let mut idx = 4899isize;
        while idx >= 29 {
            edits.remove(idx as usize);
            idx -= 211;
        }
        for n in (69..5000).step_by(251) {
            if n <= edits.len() {
                edits.insert(
                    n,
                    make_line(
                        (n as i64 + 1) * 1500 + 700,
                        &format!("Inserted line {}", n + 1),
                    ),
                );
            }
        }
        for n in (199..4800).step_by(600) {
            if n < edits.len() && n + 300 < edits.len() {
                let moved = edits.remove(n);
                edits.insert(n + 300, moved);
            }
        }
        let edits = with_ids(edits);

        let mut retimed = old.clone();
        for l in &mut retimed {
            l.start += 80;
            l.end += 80;
        }
        let retimed = with_ids(retimed);

        let reversed = with_ids(old.iter().rev().cloned().collect());
        let text = to_ass_file(&old);

        for (label, case) in [
            ("edited", &edits),
            ("retimed", &retimed),
            ("reversed", &reversed),
        ] {
            let start = Instant::now();
            let parsed = ass::parse_lines(&text).expect("parse 5000 lines");
            let result = diff::compare(&parsed, case);
            let _list = marks::build(&result, case, "v1.0", |k, a| tr(&strings, k, a));
            let ms = start.elapsed().as_millis();
            assert!(ms < 3000, "{label} took {ms} ms");
            if label == "retimed" {
                assert_eq!((result.changed, result.added, result.removed), (5000, 0, 0));
            }
            if label == "reversed" {
                assert_eq!((result.added, result.removed), (0, 0));
            }
        }
    }

    struct FullMockHost {
        strings: HashMap<String, String>,
        settings: HashMap<String, Value>,
        subscriptions: Vec<String>,
        renders: Vec<WidgetTree>,
        shown_panels: Vec<String>,
        ran_commands: Vec<String>,
        selections: Vec<(Vec<i64>, i64)>,
        doc_meta: Option<DocumentMeta>,
        snapshot_lines: Vec<Line>,
        refs: Result<VcsRefs, HostError>,
        show: Result<VcsShow, HostError>,
        marks: Vec<Mark>,
        clears: usize,
    }

    impl FullMockHost {
        fn new() -> Self {
            Self {
                strings: load_i18n(),
                settings: HashMap::new(),
                subscriptions: Vec::new(),
                renders: Vec::new(),
                shown_panels: Vec::new(),
                ran_commands: Vec::new(),
                selections: Vec::new(),
                doc_meta: Some(DocumentMeta {
                    document: 1,
                    title: "ep01.ass".to_owned(),
                    path: Some("/repo/ep01.ass".to_owned()),
                    format: "ass".to_owned(),
                    revision: 1,
                }),
                snapshot_lines: with_ids(base()),
                refs: Ok(sample_refs()),
                show: Ok(VcsShow {
                    commit: format!("3f2a1c9{}", "0".repeat(33)),
                    text: to_ass_file(&base()),
                }),
                marks: Vec::new(),
                clears: 0,
            }
        }
    }

    impl CompareHost for FullMockHost {
        fn translate(&self, key: &str, args: &[String]) -> String {
            tr(&self.strings, key, args)
        }

        fn read_document(&mut self, _document: Option<i64>) -> Result<DocumentSnapshot, HostError> {
            let meta = self.doc_meta.clone().unwrap();
            Ok(DocumentSnapshot {
                document: meta.document,
                revision: meta.revision,
                format: meta.format,
                lines: self.snapshot_lines.clone(),
            })
        }

        fn vcs_show(
            &mut self,
            _ref_name: &str,
            _document: Option<i64>,
        ) -> Result<VcsShow, HostError> {
            self.show.clone()
        }

        fn marks_clear(&mut self, _document: Option<i64>) -> Result<(), HostError> {
            self.clears += 1;
            self.marks.clear();
            Ok(())
        }

        fn marks_set(&mut self, list: &[Mark], _document: Option<i64>) -> Result<(), HostError> {
            self.marks = list.to_vec();
            Ok(())
        }
    }

    impl Host for FullMockHost {
        fn get_setting(&self, id: &str) -> Option<Value> {
            self.settings.get(id).cloned()
        }

        fn set_setting(&mut self, id: &str, value: Value) {
            self.settings.insert(id.to_owned(), value);
        }

        fn subscribe(&mut self, event: &str) -> Result<(), String> {
            self.subscriptions.push(event.to_owned());
            Ok(())
        }

        fn render_panel(&mut self, _panel_id: &str, tree: WidgetTree) {
            self.renders.push(tree);
        }

        fn show_panel(&mut self, panel_id: &str) {
            self.shown_panels.push(panel_id.to_owned());
        }

        fn documents_get(&mut self) -> Result<Option<DocumentMeta>, HostError> {
            Ok(self.doc_meta.clone())
        }

        fn vcs_refs(&mut self, _limit: u32) -> Result<VcsRefs, HostError> {
            self.refs.clone()
        }

        fn run_command(&mut self, command: &str) {
            self.ran_commands.push(command.to_owned());
        }

        fn set_selection(&mut self, lines: &[i64], active: i64) {
            self.selections.push((lines.to_vec(), active));
        }
    }

    #[test]
    fn controller_handles_init_commands_panel_events_and_save() {
        let mut host = FullMockHost::new();
        host.snapshot_lines[1].text = "Edited text.".to_owned();
        let mut ctrl = PluginController::new();

        let cmds = ctrl
            .init(
                &mut host,
                &json!({ "last-ref": "v1.0", "refresh-on-save": true }),
            )
            .expect("init");
        assert_eq!(cmds, vec!["refresh", "clear"]);
        assert_eq!(
            host.subscriptions,
            vec!["document.saved", "documents.changed"]
        );

        ctrl.on_event(&mut host, "panel.event", &json!({ "kind": "show" }));
        assert!(ctrl.state.refs.is_some());
        assert_eq!(host.renders.len(), 1);
        validate_widget_tree(host.renders.last().unwrap()).unwrap();

        ctrl.on_event(
            &mut host,
            "panel.event",
            &json!({ "widget": "compare", "kind": "click" }),
        );
        assert_eq!(host.marks.len(), 1);
        assert_eq!(host.settings.get("last-ref"), Some(&json!("v1.0")));

        ctrl.on_event(
            &mut host,
            "panel.event",
            &json!({ "widget": "changes", "kind": "activate", "value": "102" }),
        );
        assert_eq!(host.selections, vec![(vec![102], 102)]);

        ctrl.on_event(&mut host, "document.saved", &json!({}));
        assert_eq!(host.clears, 2);

        ctrl.run_command(&mut host, "clear").expect("clear");
        assert!(host.marks.is_empty());
        assert!(ctrl.state.done.is_none());

        ctrl.run_command(&mut host, "refresh").expect("refresh");
        assert_eq!(host.shown_panels, vec!["marks"]);
        assert_eq!(host.marks.len(), 1);

        assert!(ctrl.run_command(&mut host, "unknown").is_err());

        host.refs = Err(HostError {
            code: "vcs".to_owned(),
            message: "dubious ownership in repository at '/srv/my subs'".to_owned(),
            data: Some(json!({ "reason": "unsafe_repository" })),
        });
        ctrl.on_event(&mut host, "documents.changed", &json!({}));
        let prob = ctrl.state.problem.as_ref().expect("unsafe_repository");
        assert_eq!(prob.state, "unsafe_repository");
        assert_eq!(prob.folder.as_deref(), Some("/srv/my subs"));
        assert_eq!(
            prob.command.as_deref(),
            Some("git config --global --add safe.directory \"/srv/my subs\"")
        );
    }
}
