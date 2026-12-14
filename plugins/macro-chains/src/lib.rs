pub mod app;
pub mod host;
pub mod import;
pub mod model;
pub mod recorder;
pub mod replay;
pub mod store;
pub mod view;

use app::App;
use host::{Host, NotifyLevel, PANEL_ID, PanelEvent};
use model::{CommandRanEvent, MacroRanEvent};
use serde_json::{Value, json};

pub const COMMANDS: [&str; 6] = [
    "record",
    "run-slot-1",
    "run-slot-2",
    "run-slot-3",
    "run-slot-4",
    "run-slot-5",
];

pub enum Controller {
    Active(Box<App>),
    NeedsNewer,
}

impl Controller {
    pub fn init(host: &mut impl Host, plugin_id: &str) -> Self {
        if !host.supports_groups() {
            return Self::NeedsNewer;
        }
        let app = App::new(host, format!("plugin.{plugin_id}."));
        if app.store.problem.is_some() {
            let msg = host.t("unreadable", &[]);
            host.notify(&msg, NotifyLevel::Warning);
        }
        Self::Active(Box::new(app))
    }

    pub fn run_command(&mut self, host: &mut impl Host, id: &str) -> Result<Value, String> {
        if !COMMANDS.contains(&id) {
            return Err(format!("unknown command: {id}"));
        }
        match self {
            Self::NeedsNewer => {
                let msg = host.t("needs_hikarisub", &[]);
                host.notify(&msg, NotifyLevel::Warning);
                Ok(json!({}))
            }
            Self::Active(app) => {
                if id == "record" {
                    host.show_panel();
                    app.record(host);
                    return Ok(json!({}));
                }
                if let Some(slot_str) = id.strip_prefix("run-slot-")
                    && let Ok(slot) = slot_str.parse::<u8>()
                    && (1..=view::SLOTS).contains(&slot)
                {
                    app.run_slot(host, slot);
                    return Ok(json!({}));
                }
                Err(format!("unknown command: {id}"))
            }
        }
    }

    pub fn on_event(&mut self, host: &mut impl Host, name: &str, data: Value) {
        match self {
            Self::NeedsNewer => {
                if matches!(name, "panel.event" | "panel.click")
                    && let Ok(ev) = serde_json::from_value::<PanelEvent>(data)
                    && ev.panel.as_deref().is_none_or(|p| p == PANEL_ID)
                    && ev.kind == "show"
                {
                    let tree = view::needs_newer(host);
                    host.render(&tree);
                }
            }
            Self::Active(app) => match name {
                "macro.ran" => {
                    if let Ok(ev) = serde_json::from_value::<MacroRanEvent>(data) {
                        app.on_macro_ran(host, &ev);
                    }
                }
                "selection.changed" => {
                    app.on_selection_changed(host);
                }
                "command.ran" => {
                    if let Ok(ev) = serde_json::from_value::<CommandRanEvent>(data) {
                        app.on_command_ran(host, &ev);
                    }
                }
                "panel.event" | "panel.click" => {
                    if let Ok(ev) = serde_json::from_value::<PanelEvent>(data)
                        && ev.panel.as_deref().is_none_or(|p| p == PANEL_ID)
                    {
                        app.on_panel(host, &ev);
                    }
                }
                _ => {}
            },
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_entry {
    use super::*;
    use crate::host::WasmHost;
    use hikari_plugin_api::{HikariPlugin, InitContext, events};
    use std::sync::{Mutex, OnceLock};

    struct Runtime {
        controller: Controller,
        host: WasmHost,
    }

    static STATE: OnceLock<Mutex<Option<Runtime>>> = OnceLock::new();

    fn state() -> &'static Mutex<Option<Runtime>> {
        STATE.get_or_init(|| Mutex::new(None))
    }

    pub struct MacroChainsPlugin;

    impl HikariPlugin for MacroChainsPlugin {
        fn init(ctx: InitContext) -> Result<Vec<String>, String> {
            let mut host = WasmHost::new(ctx.plugin_id.clone());
            let controller = Controller::init(&mut host, &ctx.plugin_id);
            if matches!(controller, Controller::Active(_)) {
                events::subscribe("macro.ran")?;
                events::subscribe("selection.changed")?;
                events::subscribe("command.ran")?;
            }
            *state().lock().expect("plugin state lock") = Some(Runtime { controller, host });
            Ok(COMMANDS.iter().map(|s| (*s).to_owned()).collect())
        }

        fn run_command(id: &str, _args: Value, _context: Value) -> Result<Value, String> {
            let mut guard = state().lock().expect("plugin state lock");
            let runtime = guard
                .as_mut()
                .ok_or_else(|| "plugin not initialized".to_owned())?;
            runtime.controller.run_command(&mut runtime.host, id)
        }

        fn on_event(name: &str, data: Value) -> Result<(), String> {
            let mut guard = state().lock().expect("plugin state lock");
            if let Some(runtime) = guard.as_mut() {
                runtime.controller.on_event(&mut runtime.host, name, data);
            }
            Ok(())
        }
    }

    hikari_plugin_api::export_plugin!(MacroChainsPlugin);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{
        DocumentLine, ReplayHost, RunMacroParams, RunMacroResult, Selection, Translate,
    };
    use crate::import::LoadedMacro;
    use crate::model::{FieldMode, SelectMode};
    use crate::view::test_helpers::assert_valid_tree;
    use hikari_plugin_api::ui::{DialogSpec, WidgetKind, WidgetTree};
    use std::collections::BTreeMap;

    struct OlderHost {
        rendered: Vec<WidgetTree>,
        notes: Vec<(String, NotifyLevel)>,
    }

    impl Translate for OlderHost {
        fn t(&self, key: &str, _args: &[&str]) -> String {
            key.to_owned()
        }
    }

    impl ReplayHost for OlderHost {
        fn lines(&mut self) -> Vec<DocumentLine> {
            panic!("an older HikariSub gets no calls")
        }
        fn selection(&mut self) -> Selection {
            panic!("an older HikariSub gets no calls")
        }
        fn select(&mut self, _selected: &[u64], _active: Option<u64>) {
            panic!("an older HikariSub gets no calls")
        }
        fn ask_replay(&mut self, _spec: &DialogSpec) -> (Option<String>, BTreeMap<String, Value>) {
            panic!("an older HikariSub gets no calls")
        }
        fn group_begin(&mut self, _name: &str) {
            panic!("an older HikariSub gets no calls")
        }
        fn group_end(&mut self) -> usize {
            panic!("an older HikariSub gets no calls")
        }
        fn run_macro(&mut self, _params: &RunMacroParams) -> Result<RunMacroResult, String> {
            panic!("an older HikariSub gets no calls")
        }
        fn run_command(&mut self, _command: &str) -> Result<(), String> {
            panic!("an older HikariSub gets no calls")
        }
        fn job_begin(&mut self, _title: &str) -> Option<u64> {
            panic!("an older HikariSub gets no calls")
        }
        fn job_progress(&mut self, _id: Option<u64>, _fraction: f64, _text: &str) {
            panic!("an older HikariSub gets no calls")
        }
        fn job_cancelled(&mut self, _id: Option<u64>) -> bool {
            panic!("an older HikariSub gets no calls")
        }
    }

    impl Host for OlderHost {
        fn supports_groups(&self) -> bool {
            false
        }
        fn read_data_file(&mut self, _path: &str) -> Option<String> {
            panic!("an older HikariSub gets no calls")
        }
        fn write_data_file(&mut self, _path: &str, _text: &str) -> Result<(), String> {
            panic!("an older HikariSub gets no calls")
        }
        fn macros(&mut self) -> Vec<LoadedMacro> {
            panic!("an older HikariSub gets no calls")
        }
        fn command_name(&mut self, _id: &str) -> Option<String> {
            panic!("an older HikariSub gets no calls")
        }
        fn render(&mut self, tree: &WidgetTree) {
            assert_valid_tree(tree);
            self.rendered.push(tree.clone());
        }
        fn show_panel(&mut self) {}
        fn ask(
            &mut self,
            _dialog_id: &str,
            _spec: &DialogSpec,
        ) -> (Option<String>, BTreeMap<String, Value>) {
            panic!("an older HikariSub gets no calls")
        }
        fn pick_import_file(
            &mut self,
            _title: &str,
            _filter_name: &str,
        ) -> Option<(String, String)> {
            panic!("an older HikariSub gets no calls")
        }
        fn notify(&mut self, text: &str, level: NotifyLevel) {
            self.notes.push((text.to_owned(), level));
        }
        fn revision(&mut self) -> Option<u64> {
            Some(1)
        }
        fn undo(&mut self) -> bool {
            panic!("an older HikariSub gets no calls")
        }
        fn show_log(&mut self) {
            panic!("an older HikariSub gets no calls")
        }
    }

    #[test]
    fn without_undo_groups_plugin_loads_explains_and_touches_no_chain() {
        let mut h = OlderHost {
            rendered: Vec::new(),
            notes: Vec::new(),
        };
        let mut ctrl = Controller::init(&mut h, "hikarisub.macro-chains");
        ctrl.on_event(
            &mut h,
            "panel.event",
            json!({ "panel": "chains", "kind": "show" }),
        );
        let tree = &h.rendered[0];
        let WidgetKind::Column(ch) = &tree.nodes[tree.root as usize].kind else {
            panic!("expected column");
        };
        let WidgetKind::Empty(empty) = &tree.nodes[ch[0] as usize].kind else {
            panic!("expected empty");
        };
        assert_eq!(empty.text, "needs_hikarisub");

        ctrl.run_command(&mut h, "record").unwrap();
        ctrl.run_command(&mut h, "run-slot-3").unwrap();
        assert_eq!(
            h.notes,
            vec![
                ("needs_hikarisub".to_owned(), NotifyLevel::Warning),
                ("needs_hikarisub".to_owned(), NotifyLevel::Warning),
            ]
        );
    }

    #[test]
    fn every_i18n_key_referenced_in_code_exists_in_en_json() {
        let en: BTreeMap<String, String> =
            serde_json::from_str(include_str!("../i18n/en.json")).unwrap();
        let sources: [(&str, &str); 4] = [
            ("src/lib.rs", include_str!("lib.rs")),
            ("src/app.rs", include_str!("app.rs")),
            ("src/view.rs", include_str!("view.rs")),
            ("src/replay.rs", include_str!("replay.rs")),
        ];
        let mut missing = Vec::new();
        for (path, src) in sources {
            let code = src.split("#[cfg(test)]").next().unwrap_or(src);
            let mut rest = code;
            while let Some(pos) = rest.find(".t(\"") {
                rest = &rest[pos + 4..];
                if let Some(end) = rest.find('"') {
                    let key = &rest[..end];
                    if !key.is_empty()
                        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        && !key.ends_with('_')
                        && !en.contains_key(key)
                    {
                        missing.push(format!("{path}: {key}"));
                    }
                }
            }
        }
        for mode in FieldMode::ALL {
            let key = format!("mode_{}", mode.as_str());
            if !en.contains_key(&key) {
                missing.push(key);
            }
        }
        for mode in SelectMode::ALL {
            let key = format!("select_{}", mode.as_str());
            if !en.contains_key(&key) {
                missing.push(key);
            }
        }
        for why in ["not_json", "no_chains"] {
            let key = format!("import_{why}");
            if !en.contains_key(&key) {
                missing.push(key);
            }
        }
        missing.sort();
        assert!(missing.is_empty(), "missing i18n keys: {missing:?}");
    }

    #[test]
    fn credit_names_aegisubchain_and_author() {
        let en: BTreeMap<String, String> =
            serde_json::from_str(include_str!("../i18n/en.json")).unwrap();
        assert_eq!(
            en.get("credit").map(String::as_str),
            Some("Inspired by AegisubChain by arch1t3cht.")
        );
    }
}
