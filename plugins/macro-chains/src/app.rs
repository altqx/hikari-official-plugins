use crate::host::{Host, HostDataFiles, NotifyLevel, PanelEvent};
use crate::import::{self, ImportProblem};
use crate::model::{
    Chain, CommandRanEvent, Field, FieldMode, MacroRanEvent, SelectMode, Step, ValueKind,
    json_to_f64, value_display, value_kind,
};
use crate::recorder::Recorder;
use crate::replay::{self, Outcome};
use crate::store::Store;
use crate::view::{self, LibraryState, Notice, TreeBuilder};
use hikari_plugin_api::ui::{
    DialogButton, DialogSpec, ListRow, ListWidget, WidgetKind, WidgetNode,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Library,
    Recording,
    Editing,
}

pub struct App {
    pub store: Store,
    pub recorder: Recorder,
    pub mode: Mode,
    pub selected: Option<String>,
    pub rec_name: String,
    pub editing_name: Option<String>,
    pub draft: Option<Chain>,
    pub at: usize,
    pub notice: Option<Notice>,
    pub undo_revision: Option<u64>,
    pub stale: bool,
}

impl App {
    pub fn new(host: &mut impl Host, own: impl Into<String>) -> Self {
        let store = Store::open(&mut HostDataFiles(host));
        let selected = store.chains.first().map(|c| c.name.clone());
        Self {
            store,
            recorder: Recorder::new(own),
            mode: Mode::Library,
            selected,
            rec_name: String::new(),
            editing_name: None,
            draft: None,
            at: 1,
            notice: None,
            undo_revision: None,
            stale: false,
        }
    }

    fn loaded(&self, host: &mut impl Host) -> HashSet<String> {
        host.macros()
            .into_iter()
            .filter(|m| m.enabled)
            .map(|m| m.macro_name)
            .collect()
    }

    pub fn show(&mut self, host: &mut impl Host) {
        let tree = match self.mode {
            Mode::Recording => view::recording(&self.rec_name, self.recorder.steps(), host),
            Mode::Editing => {
                if let Some(draft) = &self.draft {
                    view::editor(draft, self.at, host)
                } else {
                    let loaded = self.loaded(host);
                    view::library(
                        &self.store.chains,
                        &LibraryState {
                            selected: self.selected.as_deref(),
                            notice: self.notice.as_ref(),
                        },
                        &loaded,
                        host,
                    )
                }
            }
            Mode::Library => {
                let loaded = self.loaded(host);
                self.stale = self
                    .store
                    .chains
                    .iter()
                    .any(|c| view::missing(c, &loaded).is_some());
                view::library(
                    &self.store.chains,
                    &LibraryState {
                        selected: self.selected.as_deref(),
                        notice: self.notice.as_ref(),
                    },
                    &loaded,
                    host,
                )
            }
        };
        host.render(&tree);
    }

    pub fn save(&self, host: &mut impl Host) {
        if let Err(err) = self.store.save(&mut HostDataFiles(host)) {
            let text = host.t("save_failed", &[&err]);
            host.notify(&text, NotifyLevel::Error);
        }
    }

    pub fn record(&mut self, host: &mut impl Host) {
        if self.mode == Mode::Recording {
            let name = self.rec_name.clone();
            self.stop(host, Some(&name));
            return;
        }
        let default_name = host.t("new_chain", &[]);
        self.rec_name = self.store.unique(&default_name, None);
        self.recorder.start(&self.rec_name);
        self.mode = Mode::Recording;
        self.notice = None;
        self.show(host);
    }

    pub fn stop(&mut self, host: &mut impl Host, name: Option<&str>) {
        let chain = self.recorder.stop();
        self.mode = Mode::Library;
        let Some(mut chain) = chain else {
            self.show(host);
            return;
        };
        if chain.steps.is_empty() {
            let msg = host.t("nothing_recorded", &[]);
            host.notify(&msg, NotifyLevel::Info);
        } else {
            chain.name = name
                .filter(|s| !s.is_empty())
                .unwrap_or(&self.rec_name)
                .to_owned();
            self.selected = Some(self.store.add(chain).name.clone());
            self.save(host);
        }
        self.show(host);
    }

    pub fn run_index(&mut self, host: &mut impl Host, index: usize) {
        if self.mode == Mode::Recording {
            let msg = host.t("busy_recording", &[]);
            host.notify(&msg, NotifyLevel::Warning);
            return;
        }
        if index >= self.store.chains.len() {
            return;
        }
        let mut chain = self.store.chains[index].clone();
        let report = replay::run(&mut chain, host);
        self.store.chains[index] = chain;
        if report.learned {
            self.save(host);
        }
        if report.outcome == Outcome::Failed {
            self.notice = Some(Notice {
                chain: self.store.chains[index].name.clone(),
                step: report.step.unwrap_or(1),
                message: report.message.unwrap_or_default(),
                steps: report.steps,
            });
            self.undo_revision = host.revision();
        } else {
            self.notice = None;
        }
        self.show(host);
    }

    pub fn run_named(&mut self, host: &mut impl Host, name: &str) {
        if let Some((idx, _)) = self.store.find(name) {
            self.run_index(host, idx);
        }
    }

    pub fn run_slot(&mut self, host: &mut impl Host, slot: u8) {
        if let Some(idx) = self.store.chains.iter().position(|c| c.slot == Some(slot)) {
            self.run_index(host, idx);
            return;
        }
        let s = slot.to_string();
        let msg = host.t("slot_empty", &[&s]);
        host.notify(&msg, NotifyLevel::Warning);
    }

    pub fn undo_chain(&mut self, host: &mut impl Host) {
        if host.revision() == self.undo_revision {
            host.undo();
        } else {
            let msg = host.t("undo_moved", &[]);
            host.notify(&msg, NotifyLevel::Warning);
        }
        self.notice = None;
        self.show(host);
    }

    pub fn on_macro_ran(&mut self, host: &mut impl Host, data: &MacroRanEvent) {
        if self.mode == Mode::Recording {
            self.recorder.macro_ran(data);
            self.show(host);
        }
    }

    pub fn on_selection_changed(&mut self, host: &mut impl Host) {
        if self.mode == Mode::Library && self.stale {
            self.show(host);
        }
    }

    pub fn on_command_ran(&mut self, host: &mut impl Host, data: &CommandRanEvent) {
        if self.mode == Mode::Recording {
            let name = host.command_name(&data.command);
            self.recorder.command_ran(data, name.as_deref());
            self.show(host);
        }
    }

    pub fn import(&mut self, host: &mut impl Host) {
        let title = host.t("import_title", &[]);
        let filter = host.t("json_files", &[]);
        let Some((text, file_name)) = host.pick_import_file(&title, &filter) else {
            return;
        };
        let macros = host.macros();
        let found = match import::read(&text, &macros) {
            Ok(f) => f,
            Err(why) => {
                let reason = host.t(&format!("import_{}", why.key()), &[]);
                let msg = host.t("import_failed", &[&reason]);
                host.notify(&msg, NotifyLevel::Error);
                return;
            }
        };

        let mut problems_by_chain: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for p in &found.problems {
            let entry = problems_by_chain.entry(p.chain().to_owned()).or_default();
            let text = match p {
                ImportProblem::MissingMacro { macro_name, .. } => {
                    host.t("import_missing", &[macro_name])
                }
                ImportProblem::AskedButton { step, .. } => {
                    let s = step.to_string();
                    host.t("import_asked_button", &[&s])
                }
            };
            entry.push(text);
        }

        let mut rows = Vec::with_capacity(found.chains.len());
        for (idx, chain) in found.chains.iter().enumerate() {
            let steps_str = chain.steps.len().to_string();
            let mut detail = host.t("steps", &[&steps_str]);
            let chain_problems = problems_by_chain.get(&chain.name);
            if let Some(list) = chain_problems {
                detail.push_str(" · ");
                detail.push_str(&list.join(" · "));
            }
            rows.push(ListRow {
                id: (idx + 1).to_string(),
                text: chain.name.clone(),
                detail: Some(detail),
                icon: chain_problems.map(|_| "notice-warning".to_owned()),
            });
        }

        let n = found.chains.len();
        let n_str = n.to_string();
        let mut b = TreeBuilder::default();
        let holds = b.label(
            None,
            host.t("import_holds", &[&file_name, &n_str]),
            None,
            true,
        );
        let found_list = b.push(WidgetNode {
            id: Some("found".to_owned()),
            name: None,
            tooltip: None,
            disabled: false,
            grow: false,
            kind: WidgetKind::List(ListWidget {
                rows,
                selected: None,
                height: None,
            }),
        });
        let hint = b.label(None, host.t("import_hint", &[]), Some("muted"), true);
        let credit = b.label(None, host.t("credit", &[]), Some("small"), false);
        let root = b.column(vec![holds, found_list, hint, credit]);

        let spec = DialogSpec {
            title,
            body: b.finish(root),
            buttons: vec![
                DialogButton {
                    id: "import".to_owned(),
                    text: host.t("import_n", &[&n_str]),
                    style: Some("primary".to_owned()),
                },
                DialogButton {
                    id: "cancel".to_owned(),
                    text: host.t("cancel", &[]),
                    style: None,
                },
            ],
            width: None,
            height: None,
        };
        let (button, _) = host.ask("import", &spec);
        if button.as_deref() != Some("import") || n == 0 {
            return;
        }
        let mut first = None;
        for chain in found.chains {
            let added_name = self.store.add(chain).name.clone();
            if first.is_none() {
                first = Some(added_name);
            }
        }
        self.selected = first;
        self.save(host);
        let msg = host.t("imported", &[&n_str]);
        host.notify(&msg, NotifyLevel::Info);
        self.show(host);
    }

    pub fn delete(&mut self, host: &mut impl Host) {
        let Some(chain_name) = self
            .selected
            .as_deref()
            .and_then(|s| self.store.find(s).map(|(_, c)| c.name.clone()))
        else {
            return;
        };
        let mut b = TreeBuilder::default();
        let body_lbl = b.label(None, host.t("delete_body", &[&chain_name]), None, true);
        let spec = DialogSpec {
            title: host.t("delete_title", &[]),
            body: b.finish(body_lbl),
            buttons: vec![
                DialogButton {
                    id: "delete".to_owned(),
                    text: host.t("delete", &[]),
                    style: Some("danger".to_owned()),
                },
                DialogButton {
                    id: "cancel".to_owned(),
                    text: host.t("cancel", &[]),
                    style: None,
                },
            ],
            width: None,
            height: None,
        };
        let (button, _) = host.ask("delete", &spec);
        if button.as_deref() != Some("delete") {
            return;
        }
        self.store.remove(&chain_name);
        self.selected = self.store.chains.first().map(|c| c.name.clone());
        self.save(host);
        self.show(host);
    }

    pub fn edit(&mut self, host: &mut impl Host) {
        let Some((_, chain)) = self.selected.as_deref().and_then(|s| self.store.find(s)) else {
            return;
        };
        self.editing_name = Some(chain.name.clone());
        self.draft = Some(chain.clone());
        self.at = 1;
        self.mode = Mode::Editing;
        self.notice = None;
        self.show(host);
    }

    fn keep_edit(&mut self, host: &mut impl Host) {
        let (Some(mut draft), Some(orig_name)) = (self.draft.take(), self.editing_name.take())
        else {
            return;
        };
        let Some((idx, _)) = self.store.find(&orig_name) else {
            return;
        };
        let base_name = if draft.name.is_empty() {
            orig_name
        } else {
            draft.name.clone()
        };
        draft.name = self.store.unique(&base_name, Some(idx));
        let new_slot = draft.slot;
        let new_name = draft.name.clone();
        self.store.chains[idx] = draft;
        if let Some(slot) = new_slot {
            for (i, other) in self.store.chains.iter_mut().enumerate() {
                if i != idx && other.slot == Some(slot) {
                    other.slot = None;
                }
            }
        }
        self.selected = Some(new_name);
        self.save(host);
    }

    fn on_editor(&mut self, host: &mut impl Host, e: &PanelEvent) {
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        let w = e.widget.as_deref().unwrap_or("");
        match e.kind.as_str() {
            "change" => {
                if w == "name" {
                    draft.name = value_display(&e.value);
                } else if w == "select" {
                    if let Some(step) = self.at.checked_sub(1).and_then(|i| draft.steps.get_mut(i))
                        && let Some(mode) = e.value.as_str().and_then(SelectMode::parse)
                    {
                        step.set_select(mode);
                    }
                } else if w == "show" {
                    if let Some(Step::Macro(m)) =
                        self.at.checked_sub(1).and_then(|i| draft.steps.get_mut(i))
                    {
                        m.show = e.value == Value::Bool(true);
                    }
                } else if w == "slot" {
                    draft.slot = parse_slot(&e.value);
                } else if let Some(rest) = w.strip_prefix("mode:") {
                    if let Some(step) = self.at.checked_sub(1).and_then(|i| draft.steps.get_mut(i))
                        && let Some(field) = field_at_mut(step, rest)
                        && let Some(mode) = e.value.as_str().and_then(FieldMode::parse)
                    {
                        field.mode = mode;
                        self.show(host);
                    }
                } else if let Some(rest) = w.strip_prefix("value:")
                    && let Some(step) = self.at.checked_sub(1).and_then(|i| draft.steps.get_mut(i))
                    && let Some(field) = field_at_mut(step, rest)
                {
                    field.value = coerce(field, &e.value);
                }
            }
            "select" if w == "steps" => {
                if let Some(n) = parse_usize(&e.value) {
                    self.at = n;
                }
                self.show(host);
            }
            "click" => {
                match w {
                    "move_up" if self.at > 1 && self.at <= draft.steps.len() => {
                        draft.steps.swap(self.at - 1, self.at - 2);
                        self.at -= 1;
                    }
                    "move_down" if self.at >= 1 && self.at < draft.steps.len() => {
                        draft.steps.swap(self.at - 1, self.at);
                        self.at += 1;
                    }
                    "remove_step" if self.at >= 1 && self.at <= draft.steps.len() => {
                        draft.steps.remove(self.at - 1);
                        self.at = self.at.min(draft.steps.len()).max(1);
                    }
                    "save" => {
                        self.keep_edit(host);
                        self.mode = Mode::Library;
                    }
                    "cancel" => {
                        self.draft = None;
                        self.editing_name = None;
                        self.mode = Mode::Library;
                    }
                    _ => {}
                }
                self.show(host);
            }
            _ => {}
        }
    }

    fn on_library(&mut self, host: &mut impl Host, e: &PanelEvent) {
        let mut w = e.widget.as_deref().unwrap_or("");
        let picked_name = if w == "chains" {
            e.value
                .as_str()
                .and_then(view::row_index)
                .and_then(|idx| self.store.chains.get(idx - 1))
                .map(|c| c.name.clone())
        } else {
            None
        };
        if e.kind == "select" && w == "chains" {
            if let Some(name) = picked_name {
                self.selected = Some(name);
            }
            self.show(host);
            return;
        }
        if e.kind == "activate" && w == "chains" {
            if let Some(name) = picked_name {
                self.selected = Some(name);
            }
            w = "run";
        } else if e.kind != "click" && e.kind != "menu" {
            return;
        }
        let selected_idx = self
            .selected
            .as_deref()
            .and_then(|s| self.store.find(s).map(|(i, _)| i));
        match w {
            "record" => self.record(host),
            "run" | "run_selected" => {
                if let Some(idx) = selected_idx {
                    self.run_index(host, idx);
                }
            }
            "edit" | "edit_selected" => {
                if selected_idx.is_some() {
                    self.edit(host);
                }
            }
            "import" => self.import(host),
            "delete" => self.delete(host),
            "undo_chain" => self.undo_chain(host),
            "show_log" => host.show_log(),
            _ => {}
        }
    }

    pub fn on_panel(&mut self, host: &mut impl Host, e: &PanelEvent) {
        if e.kind == "show" {
            self.show(host);
            return;
        }
        match self.mode {
            Mode::Recording => {
                let w = e.widget.as_deref().unwrap_or("");
                if e.kind == "change" && w == "rec_name" {
                    self.rec_name = value_display(&e.value);
                } else if e.kind == "click" && w == "stop" {
                    let name = e
                        .values
                        .get("rec_name")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| self.rec_name.clone());
                    self.stop(host, Some(&name));
                } else if e.kind == "click" && w == "discard" {
                    self.recorder.stop();
                    self.mode = Mode::Library;
                    self.show(host);
                }
            }
            Mode::Editing => self.on_editor(host, e),
            Mode::Library => self.on_library(host, e),
        }
    }
}

fn parse_slot(v: &Value) -> Option<u8> {
    let n = match v {
        Value::Number(num) => num.as_u64(),
        Value::String(s) => s.parse::<u64>().ok(),
        _ => None,
    }?;
    u8::try_from(n)
        .ok()
        .filter(|&s| (1..=view::SLOTS).contains(&s))
}

fn parse_usize(v: &Value) -> Option<usize> {
    match v {
        Value::Number(num) => num.as_u64().and_then(|n| usize::try_from(n).ok()),
        Value::String(s) => s.parse::<usize>().ok(),
        _ => None,
    }
}

fn field_at_mut<'a>(step: &'a mut Step, suffix: &str) -> Option<&'a mut Field> {
    let Step::Macro(m) = step else {
        return None;
    };
    let (d_str, f_str) = suffix.split_once(':')?;
    let d: usize = d_str.parse().ok()?;
    let f: usize = f_str.parse().ok()?;
    m.dialogs
        .get_mut(d.checked_sub(1)?)?
        .fields
        .get_mut(f.checked_sub(1)?)
}

fn coerce(field: &Field, value: &Value) -> Value {
    match field.kind.as_deref().and_then(value_kind) {
        Some(ValueKind::Number) => {
            if let Some(n) = value.as_i64() {
                Value::Number(n.into())
            } else if let Some(n) = value.as_u64() {
                Value::Number(n.into())
            } else if let Some(f) = json_to_f64(value) {
                if f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                    Value::Number((f as i64).into())
                } else {
                    serde_json::Number::from_f64(f)
                        .map_or_else(|| field.value.clone(), Value::Number)
                }
            } else {
                field.value.clone()
            }
        }
        Some(ValueKind::Boolean) => Value::Bool(*value == Value::Bool(true)),
        _ => {
            if value.is_null() {
                field.value.clone()
            } else {
                Value::String(value_display(value))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{
        DocumentLine, ReplayHost, RunMacroParams, RunMacroResult, Selection, Translate,
    };
    use crate::import::LoadedMacro;
    use crate::model::{Control, RanDialog, new_chain};
    use crate::replay::tests::FakeHost;
    use crate::view::test_helpers::{assert_valid_tree, find};
    use hikari_plugin_api::ui::WidgetTree;
    use serde_json::json;
    use std::collections::{HashMap, VecDeque};

    const OWN: &str = "plugin.hikarisub.macro-chains.";

    struct TestAppHost {
        replay: FakeHost,
        files: BTreeMap<String, String>,
        trees: Vec<WidgetTree>,
        asks: Vec<(String, DialogSpec)>,
        notes: Vec<String>,
        answers: VecDeque<(Option<String>, BTreeMap<String, Value>)>,
        undone: usize,
        revision: u64,
        macros: Vec<LoadedMacro>,
        names: HashMap<String, String>,
        picked: Option<String>,
        log_shown: bool,
    }

    impl TestAppHost {
        fn new(lines: &[&str]) -> Self {
            Self {
                replay: FakeHost::new(lines),
                files: BTreeMap::new(),
                trees: Vec::new(),
                asks: Vec::new(),
                notes: Vec::new(),
                answers: VecDeque::new(),
                undone: 0,
                revision: 1,
                macros: vec![
                    LoadedMacro {
                        file: "f.lua".to_owned(),
                        macro_name: "Glow".to_owned(),
                        script: String::new(),
                        enabled: true,
                    },
                    LoadedMacro {
                        file: "f.lua".to_owned(),
                        macro_name: "Fade".to_owned(),
                        script: String::new(),
                        enabled: true,
                    },
                ],
                names: HashMap::new(),
                picked: None,
                log_shown: false,
            }
        }

        fn saved_chains(&self) -> Vec<Chain> {
            let text = self
                .files
                .get(crate::store::FILE)
                .expect("chains.json saved");
            let v: Value = serde_json::from_str(text).unwrap();
            serde_json::from_value(v["chains"].clone()).unwrap()
        }
    }

    impl Translate for TestAppHost {
        fn t(&self, key: &str, args: &[&str]) -> String {
            self.replay.t(key, args)
        }
    }

    impl ReplayHost for TestAppHost {
        fn lines(&mut self) -> Vec<DocumentLine> {
            self.replay.lines()
        }
        fn selection(&mut self) -> Selection {
            self.replay.selection()
        }
        fn select(&mut self, selected: &[u64], active: Option<u64>) {
            self.replay.select(selected, active)
        }
        fn ask_replay(&mut self, spec: &DialogSpec) -> (Option<String>, BTreeMap<String, Value>) {
            self.replay.ask_replay(spec)
        }
        fn group_begin(&mut self, name: &str) {
            self.replay.group_begin(name)
        }
        fn group_end(&mut self) -> usize {
            self.replay.group_end()
        }
        fn run_macro(&mut self, params: &RunMacroParams) -> Result<RunMacroResult, String> {
            self.replay.run_macro(params)
        }
        fn run_command(&mut self, command: &str) -> Result<(), String> {
            self.replay.run_command(command)
        }
        fn job_begin(&mut self, title: &str) -> Option<u64> {
            self.replay.job_begin(title)
        }
        fn job_progress(&mut self, id: Option<u64>, fraction: f64, text: &str) {
            self.replay.job_progress(id, fraction, text)
        }
        fn job_cancelled(&mut self, id: Option<u64>) -> bool {
            self.replay.job_cancelled(id)
        }
    }

    impl Host for TestAppHost {
        fn read_data_file(&mut self, path: &str) -> Option<String> {
            self.files.get(path).cloned()
        }
        fn write_data_file(&mut self, path: &str, text: &str) -> Result<(), String> {
            self.files.insert(path.to_owned(), text.to_owned());
            Ok(())
        }
        fn macros(&mut self) -> Vec<LoadedMacro> {
            self.macros.clone()
        }
        fn command_name(&mut self, id: &str) -> Option<String> {
            self.names.get(id).cloned()
        }
        fn render(&mut self, tree: &WidgetTree) {
            assert_valid_tree(tree);
            self.trees.push(tree.clone());
        }
        fn show_panel(&mut self) {}
        fn ask(
            &mut self,
            dialog_id: &str,
            spec: &DialogSpec,
        ) -> (Option<String>, BTreeMap<String, Value>) {
            assert_valid_tree(&spec.body);
            self.asks.push((dialog_id.to_owned(), spec.clone()));
            self.answers
                .pop_front()
                .unwrap_or_else(|| (Some("cancel".to_owned()), BTreeMap::new()))
        }
        fn pick_import_file(
            &mut self,
            _title: &str,
            _filter_name: &str,
        ) -> Option<(String, String)> {
            self.picked
                .clone()
                .map(|p| (p, "arch.AegisubChain.json".to_owned()))
        }
        fn notify(&mut self, text: &str, level: NotifyLevel) {
            let suffix = match level {
                NotifyLevel::Info => "",
                NotifyLevel::Warning => " [warning]",
                NotifyLevel::Error => " [error]",
            };
            self.notes.push(format!("{text}{suffix}"));
        }
        fn revision(&mut self) -> Option<u64> {
            Some(self.revision)
        }
        fn undo(&mut self) -> bool {
            self.undone += 1;
            true
        }
        fn show_log(&mut self) {
            self.log_shown = true;
        }
    }

    fn make() -> (App, TestAppHost) {
        let mut host = TestAppHost::new(&["a", "b"]);
        let app = App::new(&mut host, OWN);
        (app, host)
    }

    fn glow_ran(blur: i64) -> MacroRanEvent {
        MacroRanEvent {
            ok: true,
            file: Some("f.lua".to_owned()),
            macro_name: "Glow".to_owned(),
            outcome: None,
            dialogs: vec![RanDialog {
                key: Some("0123456789abcdef".to_owned()),
                button: Some("Apply".to_owned()),
                values: BTreeMap::from([("blur".to_owned(), json!(blur))]),
                controls: vec![Control {
                    name: "blur".to_owned(),
                    kind: "intedit".to_owned(),
                    label: Some("Blur".to_owned()),
                    hint: Some(String::new()),
                    ..Control::default()
                }],
            }],
        }
    }

    fn click(app: &mut App, host: &mut TestAppHost, widget: &str, values: BTreeMap<String, Value>) {
        app.on_panel(
            host,
            &PanelEvent {
                kind: "click".to_owned(),
                widget: Some(widget.to_owned()),
                value: Value::Null,
                panel: None,
                values,
            },
        );
    }

    fn record_signs(app: &mut App, host: &mut TestAppHost) {
        app.record(host);
        app.on_macro_ran(host, &glow_ran(2));
        host.names.insert(
            "EDIT_LINE_DUPLICATE".to_owned(),
            "Duplicate lines".to_owned(),
        );
        app.on_command_ran(
            host,
            &CommandRanEvent {
                command: "EDIT_LINE_DUPLICATE".to_owned(),
                ok: true,
            },
        );
        click(
            app,
            host,
            "stop",
            BTreeMap::from([("rec_name".to_owned(), json!("Signs"))]),
        );
    }

    #[test]
    fn recording_turns_macros_and_commands_into_steps_and_saves() {
        let (mut a, mut h) = make();
        a.show(&mut h);
        let WidgetKind::Column(root_ch) = &h.trees[0].nodes[h.trees[0].root as usize].kind else {
            panic!("expected column");
        };
        assert!(matches!(
            h.trees[0].nodes[root_ch[1] as usize].kind,
            WidgetKind::Empty(_)
        ));
        a.record(&mut h);
        assert_eq!(a.mode, Mode::Recording);
        a.on_macro_ran(&mut h, &glow_ran(2));
        a.on_command_ran(
            &mut h,
            &CommandRanEvent {
                command: format!("{OWN}record"),
                ok: true,
            },
        );
        h.names.insert(
            "EDIT_LINE_DUPLICATE".to_owned(),
            "Duplicate lines".to_owned(),
        );
        a.on_command_ran(
            &mut h,
            &CommandRanEvent {
                command: "EDIT_LINE_DUPLICATE".to_owned(),
                ok: true,
            },
        );
        assert_eq!(a.recorder.steps().len(), 2);
        click(
            &mut a,
            &mut h,
            "stop",
            BTreeMap::from([("rec_name".to_owned(), json!("Signs"))]),
        );
        assert_eq!(a.mode, Mode::Library);
        assert_eq!(a.selected.as_deref(), Some("Signs"));
        let chains = h.saved_chains();
        assert_eq!(chains[0].name, "Signs");
        assert_eq!(
            chains[0].steps[1],
            crate::model::command_step("EDIT_LINE_DUPLICATE", Some("Duplicate lines"))
        );
    }

    #[test]
    fn record_while_recording_stops_and_nothing_recorded_saves_nothing() {
        let (mut a, mut h) = make();
        a.record(&mut h);
        a.record(&mut h);
        assert_eq!(a.mode, Mode::Library);
        assert!(!h.files.contains_key(crate::store::FILE));
        assert_eq!(h.notes[0], "nothing_recorded");
    }

    #[test]
    fn discard_throws_recording_away() {
        let (mut a, mut h) = make();
        a.record(&mut h);
        a.on_macro_ran(&mut h, &glow_ran(2));
        click(&mut a, &mut h, "discard", BTreeMap::new());
        assert_eq!(a.mode, Mode::Library);
        assert!(!h.files.contains_key(crate::store::FILE));
    }

    #[test]
    fn chain_runs_from_panel_as_one_group_with_no_notice_when_applied() {
        let (mut a, mut h) = make();
        h.replay.add_macro("Glow", |w, _| {
            w.add("glow");
            "applied"
        });
        record_signs(&mut a, &mut h);
        h.replay.add_command("EDIT_LINE_DUPLICATE", |w| {
            w.add("dup");
        });
        click(&mut a, &mut h, "run_selected", BTreeMap::new());
        assert_eq!(h.replay.groups, vec!["Signs"]);
        assert_eq!(
            h.replay.requests[0].answers[0].values,
            BTreeMap::from([("blur".to_owned(), json!(2))])
        );
        assert!(a.notice.is_none());
    }

    #[test]
    fn failed_step_stops_chain_and_undo_works_only_until_revision_moves() {
        let (mut a, mut h) = make();
        h.replay.add_macro("Glow", |w, _| {
            w.add("glow");
            "applied"
        });
        record_signs(&mut a, &mut h);
        click(&mut a, &mut h, "run_selected", BTreeMap::new());
        assert_eq!(
            a.notice,
            Some(Notice {
                chain: "Signs".to_owned(),
                step: 2,
                message: "Not now".to_owned(),
                steps: 1,
            })
        );
        click(&mut a, &mut h, "undo_chain", BTreeMap::new());
        assert_eq!(h.undone, 1);
        assert!(a.notice.is_none());

        click(&mut a, &mut h, "run_selected", BTreeMap::new());
        h.revision = 2;
        click(&mut a, &mut h, "undo_chain", BTreeMap::new());
        assert_eq!(h.undone, 1);
        assert_eq!(
            h.notes.last().map(String::as_str),
            Some("undo_moved [warning]")
        );
    }

    #[test]
    fn show_log_opens_log_panel() {
        let (mut a, mut h) = make();
        click(&mut a, &mut h, "show_log", BTreeMap::new());
        assert!(h.log_shown);
    }

    #[test]
    fn chain_does_not_run_while_recording() {
        let (mut a, mut h) = make();
        record_signs(&mut a, &mut h);
        a.record(&mut h);
        a.run_slot(&mut h, 1);
        a.selected = Some("Signs".to_owned());
        a.run_named(&mut h, "Signs");
        assert!(h.replay.groups.is_empty());
        assert_eq!(
            h.notes.last().map(String::as_str),
            Some("busy_recording [warning]")
        );
    }

    #[test]
    fn slot_command_runs_assigned_chain_and_warns_when_empty() {
        let (mut a, mut h) = make();
        h.replay.add_noop_macro("Glow");
        h.replay.add_command("EDIT_LINE_DUPLICATE", |_| {});
        record_signs(&mut a, &mut h);
        a.run_slot(&mut h, 1);
        assert_eq!(
            h.notes.last().map(String::as_str),
            Some("slot_empty(1) [warning]")
        );
        a.store.find_mut("Signs").unwrap().1.slot = Some(1);
        a.run_slot(&mut h, 1);
        assert_eq!(h.replay.groups, vec!["Signs"]);
    }

    #[test]
    fn editing_changes_copy_and_save_keeps_it_moving_slot_off_other() {
        let (mut a, mut h) = make();
        record_signs(&mut a, &mut h);
        a.store.add(new_chain("Other")).slot = Some(3);
        a.selected = Some("Signs".to_owned());
        click(&mut a, &mut h, "edit_selected", BTreeMap::new());
        assert_eq!(a.mode, Mode::Editing);
        a.on_panel(
            &mut h,
            &PanelEvent {
                kind: "change".to_owned(),
                widget: Some("mode:1:1".to_owned()),
                value: json!("ask"),
                ..Default::default()
            },
        );
        a.on_panel(
            &mut h,
            &PanelEvent {
                kind: "change".to_owned(),
                widget: Some("value:1:1".to_owned()),
                value: json!(7),
                ..Default::default()
            },
        );
        a.on_panel(
            &mut h,
            &PanelEvent {
                kind: "change".to_owned(),
                widget: Some("slot".to_owned()),
                value: json!("3"),
                ..Default::default()
            },
        );
        a.on_panel(
            &mut h,
            &PanelEvent {
                kind: "select".to_owned(),
                widget: Some("steps".to_owned()),
                value: json!("2"),
                ..Default::default()
            },
        );
        a.on_panel(
            &mut h,
            &PanelEvent {
                kind: "change".to_owned(),
                widget: Some("select".to_owned()),
                value: json!("keep"),
                ..Default::default()
            },
        );
        let Step::Macro(ref orig_m) = a.store.find("Signs").unwrap().1.steps[0] else {
            panic!("expected macro");
        };
        assert_eq!(orig_m.dialogs[0].fields[0].mode, FieldMode::Constant);

        a.on_panel(
            &mut h,
            &PanelEvent {
                kind: "change".to_owned(),
                widget: Some("name".to_owned()),
                value: json!("Signs 2"),
                ..Default::default()
            },
        );
        click(&mut a, &mut h, "save", BTreeMap::new());
        assert_eq!(a.mode, Mode::Library);
        assert_eq!(a.selected.as_deref(), Some("Signs 2"));
        let (_, chain) = a.store.find("Signs 2").unwrap();
        let Step::Macro(ref saved_m) = chain.steps[0] else {
            panic!("expected macro");
        };
        assert_eq!(saved_m.dialogs[0].fields[0].mode, FieldMode::Ask);
        assert_eq!(saved_m.dialogs[0].fields[0].value, json!(7));
        assert_eq!(chain.steps[1].select(), SelectMode::Keep);
        assert_eq!(chain.slot, Some(3));
        assert_eq!(a.store.find("Other").unwrap().1.slot, None);
        assert_eq!(h.saved_chains()[0].name, "Signs 2");
    }

    #[test]
    fn cancel_leaves_chain_unchanged_after_moving_and_removing_steps() {
        let (mut a, mut h) = make();
        record_signs(&mut a, &mut h);
        click(&mut a, &mut h, "edit_selected", BTreeMap::new());
        a.on_panel(
            &mut h,
            &PanelEvent {
                kind: "select".to_owned(),
                widget: Some("steps".to_owned()),
                value: json!("2"),
                ..Default::default()
            },
        );
        click(&mut a, &mut h, "move_up", BTreeMap::new());
        assert!(matches!(
            a.draft.as_ref().unwrap().steps[0],
            Step::Command(_)
        ));
        assert_eq!(a.at, 1);
        click(&mut a, &mut h, "remove_step", BTreeMap::new());
        assert_eq!(a.draft.as_ref().unwrap().steps.len(), 1);
        click(&mut a, &mut h, "cancel", BTreeMap::new());
        assert_eq!(a.store.find("Signs").unwrap().1.steps.len(), 2);
    }

    #[test]
    fn delete_asks_first() {
        let (mut a, mut h) = make();
        record_signs(&mut a, &mut h);
        click(&mut a, &mut h, "delete", BTreeMap::new());
        assert!(a.store.find("Signs").is_some());
        h.answers
            .push_back((Some("delete".to_owned()), BTreeMap::new()));
        click(&mut a, &mut h, "delete", BTreeMap::new());
        assert!(a.store.find("Signs").is_none());
        assert!(a.selected.is_none());
        assert!(h.saved_chains().is_empty());
    }

    const EXPORT: &str = r#"{"config":{"chains":{"Fade fix":[{"macro":"Fade","select":"keep","dialogs":[
      {"values":{"ms":{"value":200,"mode":"user"}},"button":{"value":"OK","mode":"const"}}]}]}}}"#;

    #[test]
    fn import_reads_aegisubchain_shows_preview_and_adds_on_confirm() {
        let (mut a, mut h) = make();
        h.picked = Some(EXPORT.to_owned());
        a.import(&mut h);
        assert_eq!(h.asks[0].0, "import");
        assert!(a.store.chains.is_empty());
        h.answers
            .push_back((Some("import".to_owned()), BTreeMap::new()));
        a.import(&mut h);
        let Step::Macro(ref s) = a.store.find("Fade fix").unwrap().1.steps[0] else {
            panic!("expected macro");
        };
        assert!(s.learn);
        assert_eq!(a.selected.as_deref(), Some("Fade fix"));
        assert_eq!(h.saved_chains()[0].name, "Fade fix");
        assert_eq!(h.notes.last().map(String::as_str), Some("imported(1)"));
    }

    #[test]
    fn unreadable_import_file_notifies_reason() {
        let (mut a, mut h) = make();
        h.picked = Some("{".to_owned());
        a.import(&mut h);
        assert!(h.asks.is_empty());
        assert!(h.notes[0].starts_with("import_failed"));
    }

    #[test]
    fn imported_chain_learns_dialogs_on_run_and_saves() {
        let (mut a, mut h) = make();
        h.replay.add_noop_macro("Fade");
        h.replay.dialogs.insert(
            "Fade".to_owned(),
            vec![RanDialog {
                key: Some("fedcba9876543210".to_owned()),
                button: Some("OK".to_owned()),
                values: BTreeMap::from([
                    ("ms".to_owned(), json!(250)),
                    ("curve".to_owned(), json!("linear")),
                ]),
                controls: vec![
                    Control {
                        name: "ms".to_owned(),
                        kind: "intedit".to_owned(),
                        label: Some("ms".to_owned()),
                        hint: Some(String::new()),
                        ..Control::default()
                    },
                    Control {
                        name: "curve".to_owned(),
                        kind: "dropdown".to_owned(),
                        label: Some("Curve".to_owned()),
                        hint: Some(String::new()),
                        ..Control::default()
                    },
                ],
            }],
        );
        h.picked = Some(EXPORT.to_owned());
        h.answers
            .push_back((Some("import".to_owned()), BTreeMap::new()));
        h.replay.answer = (
            Some("run".to_owned()),
            BTreeMap::from([("s1-d1-ms".to_owned(), json!(250))]),
        );
        a.import(&mut h);
        click(&mut a, &mut h, "run_selected", BTreeMap::new());
        assert_eq!(
            h.replay.requests[0].answers[0].values,
            BTreeMap::from([("ms".to_owned(), json!(250))])
        );
        let saved = h.saved_chains();
        let Step::Macro(ref step) = saved[0].steps[0] else {
            panic!("expected macro");
        };
        assert!(!step.learn);
        assert_eq!(step.dialogs[0].key.as_deref(), Some("fedcba9876543210"));
        assert_eq!(step.dialogs[0].fields[1].mode, FieldMode::Exclude);
        assert_eq!(a.mode, Mode::Library);
    }

    #[test]
    fn list_names_chains_by_place_and_selecting_row_selects_chain() {
        let (mut a, mut h) = make();
        record_signs(&mut a, &mut h);
        a.store.add(new_chain("Fade fix: 2 / final"));
        a.show(&mut h);
        let WidgetKind::List(list) = &find(h.trees.last().unwrap(), "chains").unwrap().kind else {
            panic!("expected list");
        };
        assert_eq!(list.rows[1].id, "c2");
        assert_eq!(list.rows[1].text, "Fade fix: 2 / final");
        a.on_panel(
            &mut h,
            &PanelEvent {
                kind: "select".to_owned(),
                widget: Some("chains".to_owned()),
                value: json!("c2"),
                ..Default::default()
            },
        );
        assert_eq!(a.selected.as_deref(), Some("Fade fix: 2 / final"));
        let WidgetKind::List(list2) = &find(h.trees.last().unwrap(), "chains").unwrap().kind else {
            panic!("expected list");
        };
        assert_eq!(list2.selected.as_deref(), Some("c2"));
        a.on_panel(
            &mut h,
            &PanelEvent {
                kind: "select".to_owned(),
                widget: Some("chains".to_owned()),
                value: json!("c9"),
                ..Default::default()
            },
        );
        assert_eq!(a.selected.as_deref(), Some("Fade fix: 2 / final"));
    }

    #[test]
    fn import_list_names_chains_by_place_too() {
        let (mut a, mut h) = make();
        h.picked = Some(
            r#"{"config":{"chains":{"Fade fix":[{"macro":"Fade","dialogs":[]}]}}}"#.to_owned(),
        );
        a.import(&mut h);
        let WidgetKind::List(list) = &find(&h.asks[0].1.body, "found").unwrap().kind else {
            panic!("expected list");
        };
        assert_eq!(list.rows[0].id, "1");
        assert_eq!(list.rows[0].text, "Fade fix");
    }

    #[test]
    fn stale_missing_macro_refreshes_on_selection_change_until_loaded() {
        let (mut a, mut h) = make();
        record_signs(&mut a, &mut h);
        h.macros.clear();
        a.show(&mut h);
        let before = h.trees.len();
        let WidgetKind::List(list) = &find(&h.trees[before - 1], "chains").unwrap().kind else {
            panic!("expected list");
        };
        assert_eq!(list.rows[0].icon.as_deref(), Some("notice-warning"));

        h.macros = vec![LoadedMacro {
            file: "f.lua".to_owned(),
            macro_name: "Glow".to_owned(),
            script: String::new(),
            enabled: true,
        }];
        a.on_selection_changed(&mut h);
        assert_eq!(h.trees.len(), before + 1);
        let WidgetKind::List(list2) = &find(h.trees.last().unwrap(), "chains").unwrap().kind else {
            panic!("expected list");
        };
        assert_eq!(list2.rows[0].icon, None);

        a.on_selection_changed(&mut h);
        assert_eq!(h.trees.len(), before + 1);
    }

    #[test]
    fn stored_chain_comes_back_on_next_start_first_one_chosen() {
        let (mut a, mut h) = make();
        record_signs(&mut a, &mut h);
        let again = App::new(&mut h, OWN);
        assert_eq!(again.selected.as_deref(), Some("Signs"));
    }
}
