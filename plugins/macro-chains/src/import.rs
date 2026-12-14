use crate::model::{
    Chain, Control, Dialog, Field, FieldMode, MacroStep, SelectMode, Step, new_chain,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedMacro {
    #[serde(default)]
    pub file: String,
    #[serde(rename = "macro", default)]
    pub macro_name: String,
    #[serde(default)]
    pub script: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportProblem {
    MissingMacro {
        chain: String,
        step: usize,
        macro_name: String,
    },
    AskedButton {
        chain: String,
        step: usize,
    },
}

impl ImportProblem {
    pub fn chain(&self) -> &str {
        match self {
            Self::MissingMacro { chain, .. } | Self::AskedButton { chain, .. } => chain,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportResult {
    pub chains: Vec<Chain>,
    pub problems: Vec<ImportProblem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportError {
    NotJson(String),
    NoChains,
}

impl ImportError {
    pub const fn key(&self) -> &'static str {
        match self {
            Self::NotJson(_) => "not_json",
            Self::NoChains => "no_chains",
        }
    }
}

fn list(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(arr) => arr.iter().collect(),
        Value::Object(map) => {
            let mut entries: Vec<(f64, &Value)> = map
                .iter()
                .filter_map(|(k, val)| k.parse::<f64>().ok().map(|n| (n, val)))
                .collect();
            entries.sort_by(|a, b| a.0.total_cmp(&b.0));
            entries.into_iter().map(|(_, val)| val).collect()
        }
        _ => Vec::new(),
    }
}

fn chains_in(root: &Value) -> Option<&Map<String, Value>> {
    let obj = root.as_object()?;
    if let Some(chains) = obj
        .get("config")
        .and_then(Value::as_object)
        .and_then(|c| c.get("chains"))
        .and_then(Value::as_object)
    {
        return Some(chains);
    }
    if let Some(chains) = obj.get("chains").and_then(Value::as_object) {
        return Some(chains);
    }
    for v in obj.values() {
        let items = list(v);
        if let Some(first) = items.first().and_then(|x| x.as_object())
            && first
                .get("macro")
                .is_some_and(|m| !m.is_null() && *m != Value::Bool(false))
        {
            return Some(obj);
        }
    }
    None
}

fn leaf_name(name: &str) -> Option<&str> {
    name.rsplit('/').next().filter(|s| !s.is_empty())
}

fn resolve<'a>(name: &str, macros: &'a [LoadedMacro]) -> Option<&'a LoadedMacro> {
    let leaf = leaf_name(name);
    let mut by_leaf = None;
    for m in macros {
        if m.macro_name == name {
            return Some(m);
        }
        if by_leaf.is_none() && leaf.is_some() && leaf_name(&m.macro_name) == leaf {
            by_leaf = Some(m);
        }
    }
    by_leaf
}

fn aegisub_mode(mode: &str) -> Option<FieldMode> {
    match mode {
        "const" => Some(FieldMode::Constant),
        "user" => Some(FieldMode::Ask),
        "exclude" => Some(FieldMode::Exclude),
        _ => None,
    }
}

fn dialog_of(saved: &Value) -> (Dialog, Option<String>) {
    let mut fields = Vec::new();
    if let Some(values) = saved.get("values").and_then(Value::as_object) {
        let mut names: Vec<&String> = values.keys().collect();
        names.sort();
        for name in names {
            let v = &values[name];
            let mode = v.get("mode").and_then(Value::as_str).and_then(aegisub_mode);
            if let Some(mode) = mode
                && mode != FieldMode::Exclude
            {
                let val = v
                    .get("value")
                    .filter(|x| !x.is_null())
                    .or_else(|| v.get("text"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let kind = v.get("class").and_then(Value::as_str).map(str::to_owned);
                let title = v
                    .get("flabel")
                    .and_then(Value::as_str)
                    .map_or_else(|| name.clone(), str::to_owned);
                let items = v.get("items").and_then(Value::as_array).map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                });
                let control = Control {
                    name: name.clone(),
                    kind: kind.clone().unwrap_or_default(),
                    label: None,
                    hint: v.get("hint").and_then(Value::as_str).map(str::to_owned),
                    items,
                    min: v.get("min").and_then(Value::as_f64),
                    max: v.get("max").and_then(Value::as_f64),
                    step: v.get("step").and_then(Value::as_f64),
                    extra: BTreeMap::new(),
                };
                fields.push(Field {
                    name: name.clone(),
                    kind,
                    mode,
                    value: val,
                    title: Some(title),
                    control,
                });
            }
        }
    }
    let button = saved.get("button").and_then(Value::as_object);
    let button_val = button
        .and_then(|b| b.get("value"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let button_mode = button
        .and_then(|b| b.get("mode"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let dlg = Dialog {
        key: None,
        partial: true,
        button: button_val,
        controls: Vec::new(),
        fields,
    };
    (dlg, button_mode)
}

pub fn read(text: &str, macros: &[LoadedMacro]) -> Result<ImportResult, ImportError> {
    let root: Value =
        serde_json::from_str(text).map_err(|e| ImportError::NotJson(e.to_string()))?;
    let saved = chains_in(&root).ok_or(ImportError::NoChains)?;
    let mut names: Vec<&String> = saved.keys().collect();
    names.sort();

    let mut chains = Vec::new();
    let mut problems = Vec::new();
    for name in names {
        let mut chain = new_chain(name.as_str());
        for (idx, s) in list(&saved[name]).into_iter().enumerate() {
            let step_num = idx + 1;
            let raw_macro = s
                .get("macro")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let select = s
                .get("select")
                .and_then(Value::as_str)
                .and_then(SelectMode::parse)
                .unwrap_or(SelectMode::Macro);
            let mut step = MacroStep {
                file: None,
                macro_name: raw_macro,
                select,
                show: false,
                learn: true,
                missing: false,
                dialogs: Vec::new(),
            };
            if let Some(found) = resolve(&step.macro_name, macros) {
                step.file = Some(found.file.clone());
                step.macro_name = found.macro_name.clone();
            } else {
                step.missing = true;
                problems.push(ImportProblem::MissingMacro {
                    chain: name.clone(),
                    step: step_num,
                    macro_name: step.macro_name.clone(),
                });
            }
            if let Some(dialogs) = s.get("dialogs") {
                for d in list(dialogs) {
                    let (dlg, button_mode) = dialog_of(d);
                    match button_mode.as_deref() {
                        Some("passthrough" | "passthrough_defaults") => step.show = true,
                        Some("user") => problems.push(ImportProblem::AskedButton {
                            chain: name.clone(),
                            step: step_num,
                        }),
                        _ => {}
                    }
                    step.dialogs.push(dlg);
                }
            }
            chain.steps.push(Step::Macro(step));
        }
        chains.push(chain);
    }
    Ok(ImportResult { chains, problems })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AnswerControl, Step};
    use crate::replay::{self, tests::FakeHost};
    use serde_json::json;

    const CONFIG: &str = r#"{"config": {"chain_menu": "AegisubChain Chains/", "chains": {
      "Signs": [
        {"macro": "Typesetting/Fade", "select": "keep", "dialogs": [
          {"values": {"in": {"value": 200, "mode": "const"},
                      "out": {"value": 300, "mode": "user", "flabel": "Fade out", "class": "intedit", "min": 0, "max": 5000},
                      "skip": {"value": true, "mode": "exclude"}},
           "button": {"value": "Apply", "mode": "const"}}]},
        {"macro": "Split", "select": "changed", "dialogs": [{"button": {"mode": "passthrough"}}]}
      ],
      "Lost": [{"macro": "Gone/Away", "dialogs": [{"values": {}, "button": {"value": "OK", "mode": "user"}}]}]
    }}}"#;

    fn sample_macros() -> Vec<LoadedMacro> {
        vec![
            LoadedMacro {
                file: "fade.lua".to_owned(),
                macro_name: "Typesetting/Fade".to_owned(),
                script: "Fade".to_owned(),
                enabled: true,
            },
            LoadedMacro {
                file: "kara.lua".to_owned(),
                macro_name: "Karaoke/Split".to_owned(),
                script: "Kara".to_owned(),
                enabled: true,
            },
        ]
    }

    #[test]
    fn imports_aegisubchain_config_with_modes_selection_and_scripts() {
        let result = read(CONFIG, &sample_macros()).unwrap();
        assert_eq!(result.chains.len(), 2);
        let signs = &result.chains[1];
        assert_eq!(signs.name, "Signs");
        let Step::Macro(ref fade) = signs.steps[0] else {
            panic!("expected macro step");
        };
        assert_eq!(fade.file.as_deref(), Some("fade.lua"));
        assert_eq!(fade.macro_name, "Typesetting/Fade");
        assert_eq!(fade.select, SelectMode::Keep);
        assert!(fade.learn);
        assert!(!fade.show);
        let fields = &fade.dialogs[0].fields;
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].name, "in");
        assert_eq!(fields[0].mode, FieldMode::Constant);
        assert_eq!(fields[0].value, json!(200));
        assert_eq!(fields[1].name, "out");
        assert_eq!(fields[1].mode, FieldMode::Ask);
        assert_eq!(fields[1].title.as_deref(), Some("Fade out"));
        assert_eq!(fields[1].control.max, Some(5000.0));
        assert_eq!(fade.dialogs[0].button, "Apply");

        let Step::Macro(ref split) = signs.steps[1] else {
            panic!("expected macro step");
        };
        assert_eq!(split.file.as_deref(), Some("kara.lua"));
        assert_eq!(split.macro_name, "Karaoke/Split");
        assert_eq!(split.select, SelectMode::Changed);
        assert!(split.show);
    }

    #[test]
    fn unsupported_items_are_reported_and_chain_is_kept() {
        let result = read(CONFIG, &sample_macros()).unwrap();
        let lost = &result.chains[0];
        let Step::Macro(ref s) = lost.steps[0] else {
            panic!("expected macro step");
        };
        assert_eq!(lost.name, "Lost");
        assert!(s.missing);
        assert_eq!(s.macro_name, "Gone/Away");
        assert_eq!(
            result.problems,
            vec![
                ImportProblem::MissingMacro {
                    chain: "Lost".to_owned(),
                    step: 1,
                    macro_name: "Gone/Away".to_owned(),
                },
                ImportProblem::AskedButton {
                    chain: "Lost".to_owned(),
                    step: 1,
                },
            ]
        );
    }

    #[test]
    fn exported_selection_of_chains_imports_too() {
        let result = read(
            r#"{"Quick": [{"macro": "Typesetting/Fade", "dialogs": []}]}"#,
            &sample_macros(),
        )
        .unwrap();
        let Step::Macro(ref s) = result.chains[0].steps[0] else {
            panic!("expected macro step");
        };
        assert_eq!(result.chains[0].name, "Quick");
        assert_eq!(s.file.as_deref(), Some("fade.lua"));
        assert_eq!(s.select, SelectMode::Macro);
    }

    #[test]
    fn invalid_text_is_refused_with_reason() {
        assert!(matches!(
            read("{not json", &sample_macros()),
            Err(ImportError::NotJson(_))
        ));
        assert_eq!(
            read(r#"{"config": {"path": ""}}"#, &sample_macros()),
            Err(ImportError::NoChains)
        );
    }

    #[test]
    fn imported_dialog_answered_by_field_names_until_run_teaches_controls() {
        let mut chain = read(CONFIG, &sample_macros()).unwrap().chains.remove(1);
        let mut host = FakeHost::new(&["a"]);
        host.add_noop_macro("Typesetting/Fade");
        host.add_noop_macro("Karaoke/Split");
        host.answer = (
            Some("run".to_owned()),
            BTreeMap::from([("s1-d1-out".to_owned(), json!(400))]),
        );
        let report = replay::run(&mut chain, &mut host);
        assert_eq!(report.outcome, replay::Outcome::Applied);
        let ans = &host.requests[0].answers[0];
        assert_eq!(
            ans.values,
            BTreeMap::from([
                ("in".to_owned(), json!(200)),
                ("out".to_owned(), json!(400))
            ])
        );
        assert_eq!(
            ans.controls,
            Some(vec![
                AnswerControl {
                    kind: "edit".to_owned(),
                    name: "in".to_owned(),
                },
                AnswerControl {
                    kind: "intedit".to_owned(),
                    name: "out".to_owned(),
                },
            ])
        );
        assert_eq!(host.requests[1].show, "prefilled");
    }

    #[test]
    fn imports_object_keyed_lists_and_text_value_fallback() {
        let raw = r#"{"chains":{"Ordered":{"2":{"macro":"Split","dialogs":{"1":{"button":{"mode":"passthrough_defaults"}}}},"1":{"macro":"Typesetting/Fade","dialogs":{"1":{"values":{"tag":{"text":"\\blur1","mode":"const","class":"edit"}},"button":{"value":"OK","mode":"const"}}}}}}}"#;
        let res = read(raw, &sample_macros()).unwrap();
        assert_eq!(res.chains.len(), 1);
        let chain = &res.chains[0];
        let Step::Macro(ref first) = chain.steps[0] else {
            panic!("expected macro");
        };
        let Step::Macro(ref second) = chain.steps[1] else {
            panic!("expected macro");
        };
        assert_eq!(first.macro_name, "Typesetting/Fade");
        assert_eq!(first.dialogs[0].fields[0].value, json!("\\blur1"));
        assert_eq!(second.macro_name, "Karaoke/Split");
        assert!(second.show);
    }
}
