use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const FORMAT: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldMode {
    Constant,
    Ask,
    Exclude,
}

impl FieldMode {
    pub const ALL: [Self; 3] = [Self::Constant, Self::Ask, Self::Exclude];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::Ask => "ask",
            Self::Exclude => "exclude",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "constant" => Some(Self::Constant),
            "ask" => Some(Self::Ask),
            "exclude" => Some(Self::Exclude),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectMode {
    Macro,
    Keep,
    Changed,
}

impl SelectMode {
    pub const ALL: [Self; 3] = [Self::Macro, Self::Keep, Self::Changed];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Macro => "macro",
            Self::Keep => "keep",
            Self::Changed => "changed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "macro" => Some(Self::Macro),
            "keep" => Some(Self::Keep),
            "changed" => Some(Self::Changed),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    String,
    Number,
    Boolean,
}

pub fn value_kind(kind: &str) -> Option<ValueKind> {
    match kind {
        "edit" | "textbox" | "dropdown" | "color" | "coloralpha" | "alpha" => {
            Some(ValueKind::String)
        }
        "intedit" | "floatedit" => Some(ValueKind::Number),
        "checkbox" => Some(ValueKind::Boolean),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Control {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub mode: FieldMode,
    #[serde(default)]
    pub value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub control: Control,
}

impl Field {
    pub fn display_title(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Dialog {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
    #[serde(default)]
    pub button: String,
    #[serde(default)]
    pub controls: Vec<Control>,
    #[serde(default)]
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RanDialog {
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub button: Option<String>,
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
    #[serde(default)]
    pub controls: Vec<Control>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MacroStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(rename = "macro")]
    pub macro_name: String,
    pub select: SelectMode,
    #[serde(default)]
    pub show: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub learn: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub missing: bool,
    #[serde(default)]
    pub dialogs: Vec<Dialog>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandStep {
    pub command: String,
    pub name: String,
    pub select: SelectMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Step {
    Macro(MacroStep),
    Command(CommandStep),
}

impl Step {
    pub fn title(&self) -> &str {
        match self {
            Self::Macro(m) => &m.macro_name,
            Self::Command(c) => &c.name,
        }
    }

    pub fn select(&self) -> SelectMode {
        match self {
            Self::Macro(m) => m.select,
            Self::Command(c) => c.select,
        }
    }

    pub fn set_select(&mut self, mode: SelectMode) {
        match self {
            Self::Macro(m) => m.select = mode,
            Self::Command(c) => c.select = mode,
        }
    }

    pub fn dialogs(&self) -> &[Dialog] {
        match self {
            Self::Macro(m) => &m.dialogs,
            Self::Command(_) => &[],
        }
    }

    pub fn is_macro(&self) -> bool {
        matches!(self, Self::Macro(_))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chain {
    #[serde(default = "default_format")]
    pub format: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

fn default_format() -> u32 {
    FORMAT
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MacroRanEvent {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(rename = "macro", default)]
    pub macro_name: String,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub dialogs: Vec<RanDialog>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CommandRanEvent {
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub ok: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AskedField {
    pub id: String,
    pub step: usize,
    pub dialog: usize,
    pub field: Field,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerControl {
    pub kind: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DialogAnswer {
    pub values: BTreeMap<String, Value>,
    pub button: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controls: Option<Vec<AnswerControl>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

pub fn new_chain(name: impl Into<String>) -> Chain {
    Chain {
        format: FORMAT,
        name: name.into(),
        slot: None,
        steps: Vec::new(),
    }
}

pub fn dialog(ran: &RanDialog) -> Dialog {
    let mut fields = Vec::new();
    for control in &ran.controls {
        if let Some(value) = ran.values.get(&control.name)
            && !value.is_null()
            && !control.name.is_empty()
        {
            let title = control
                .label
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| control.hint.as_deref().filter(|s| !s.is_empty()))
                .unwrap_or(&control.name)
                .to_owned();
            fields.push(Field {
                name: control.name.clone(),
                kind: Some(control.kind.clone()),
                mode: FieldMode::Constant,
                value: value.clone(),
                title: Some(title),
                control: control.clone(),
            });
        }
    }
    Dialog {
        key: ran.key.clone(),
        partial: false,
        button: ran.button.clone().unwrap_or_default(),
        controls: ran.controls.clone(),
        fields,
    }
}

pub fn macro_step(ran: &MacroRanEvent) -> Step {
    let dialogs = ran.dialogs.iter().map(dialog).collect();
    Step::Macro(MacroStep {
        file: ran.file.clone(),
        macro_name: ran.macro_name.clone(),
        select: SelectMode::Macro,
        show: false,
        learn: false,
        missing: false,
        dialogs,
    })
}

pub fn command_step(command: impl Into<String>, name: Option<&str>) -> Step {
    let command = command.into();
    let name = name
        .filter(|s| !s.is_empty())
        .map_or_else(|| command.clone(), str::to_owned);
    Step::Command(CommandStep {
        command,
        name,
        select: SelectMode::Macro,
    })
}

pub fn asked(chain: &Chain) -> Vec<AskedField> {
    let mut out = Vec::new();
    for (s_idx, step) in chain.steps.iter().enumerate() {
        let s = s_idx + 1;
        for (d_idx, dlg) in step.dialogs().iter().enumerate() {
            let d = d_idx + 1;
            for field in &dlg.fields {
                if field.mode == FieldMode::Ask {
                    out.push(AskedField {
                        id: format!("s{s}-d{d}-{}", field.name),
                        step: s,
                        dialog: d,
                        field: field.clone(),
                    });
                }
            }
        }
    }
    out
}

pub fn answer(dlg: &Dialog, asked: Option<&BTreeMap<String, Value>>) -> DialogAnswer {
    let mut values = BTreeMap::new();
    for field in &dlg.fields {
        match field.mode {
            FieldMode::Constant => {
                values.insert(field.name.clone(), field.value.clone());
            }
            FieldMode::Ask => {
                let v = asked
                    .and_then(|m| m.get(&field.name))
                    .filter(|v| !v.is_null())
                    .unwrap_or(&field.value);
                values.insert(field.name.clone(), v.clone());
            }
            FieldMode::Exclude => {}
        }
    }
    let (controls, key) = if !dlg.controls.is_empty() && !dlg.partial {
        let controls = dlg
            .controls
            .iter()
            .map(|c| AnswerControl {
                kind: c.kind.clone(),
                name: c.name.clone(),
            })
            .collect();
        (Some(controls), None)
    } else if dlg.key.is_some() {
        (None, dlg.key.clone())
    } else {
        let controls = dlg
            .fields
            .iter()
            .map(|f| AnswerControl {
                kind: f.kind.clone().unwrap_or_else(|| "edit".to_owned()),
                name: f.name.clone(),
            })
            .collect();
        (Some(controls), None)
    };
    DialogAnswer {
        values,
        button: dlg.button.clone(),
        controls,
        key,
    }
}

pub fn learn(step: &mut MacroStep, ran_dialogs: &[RanDialog]) {
    for (i, ran) in ran_dialogs.iter().enumerate() {
        let mut fresh = dialog(ran);
        if let Some(old) = step.dialogs.get(i) {
            let mut by_name: BTreeMap<&str, &Field> = BTreeMap::new();
            for f in &old.fields {
                by_name.insert(f.name.as_str(), f);
            }
            for f in &mut fresh.fields {
                if let Some(was) = by_name.get(f.name.as_str()) {
                    f.mode = was.mode;
                    f.value = was.value.clone();
                    if was.title.is_some() {
                        f.title = was.title.clone();
                    }
                } else if old.partial {
                    f.mode = FieldMode::Exclude;
                }
            }
            if !old.button.is_empty() {
                fresh.button = old.button.clone();
            }
        }
        if i < step.dialogs.len() {
            step.dialogs[i] = fresh;
        } else {
            step.dialogs.push(fresh);
        }
    }
    step.learn = false;
}

pub fn validate_value(value: &Value) -> Result<(), String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "a chain is an object".to_owned())?;
    let name = obj.get("name").and_then(Value::as_str).unwrap_or_default();
    if name.is_empty() {
        return Err("a chain needs a name".to_owned());
    }
    let steps = obj
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| "a chain needs steps".to_owned())?;
    for (idx, step) in steps.iter().enumerate() {
        let at = format!("step {}: ", idx + 1);
        let step_obj = step
            .as_object()
            .ok_or_else(|| format!("{at}unknown selection mode"))?;
        let select = step_obj
            .get("select")
            .and_then(Value::as_str)
            .and_then(SelectMode::parse);
        if select.is_none() {
            return Err(format!("{at}unknown selection mode"));
        }
        match step_obj.get("kind").and_then(Value::as_str) {
            Some("macro") => {
                let macro_name = step_obj
                    .get("macro")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if macro_name.is_empty() {
                    return Err(format!("{at}no macro"));
                }
                if let Some(dialogs) = step_obj.get("dialogs").and_then(Value::as_array) {
                    for dlg in dialogs {
                        if let Some(fields) = dlg.get("fields").and_then(Value::as_array) {
                            for field in fields {
                                let mode = field
                                    .get("mode")
                                    .and_then(Value::as_str)
                                    .and_then(FieldMode::parse);
                                if mode.is_none() {
                                    let fname = field
                                        .get("name")
                                        .map_or_else(|| "nil".to_owned(), value_display);
                                    return Err(format!("{at}unknown mode for {fname}"));
                                }
                            }
                        }
                    }
                }
            }
            Some("command") if step_obj.get("command").and_then(Value::as_str).is_some() => {}
            _ => return Err(format!("{at}unknown kind of step")),
        }
    }
    Ok(())
}

pub fn validate(chain: &Chain) -> Result<(), String> {
    let value = serde_json::to_value(chain).map_err(|e| e.to_string())?;
    validate_value(&value)
}

pub fn parse_validated_chain(value: &Value) -> Result<Chain, String> {
    validate_value(value)?;
    serde_json::from_value(value.clone()).map_err(|e| e.to_string())
}

pub fn value_display(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn json_to_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

pub fn canonical_line_fields(map: &Map<String, Value>) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for (k, v) in map {
        if k != "row" {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_ran() -> MacroRanEvent {
        serde_json::from_value(json!({
            "file": "fade.lua",
            "macro": "Fade",
            "ok": true,
            "outcome": "applied",
            "dialogs": [{
                "key": "0123456789abcdef",
                "button": "Apply",
                "values": { "tags": "\\blur2", "count": 3, "flag": true },
                "controls": [
                    { "name": "tags", "kind": "edit", "hint": "Tags to add" },
                    { "name": "count", "kind": "intedit", "min": 0, "max": 9 },
                    { "name": "flag", "kind": "checkbox", "label": "Keep" }
                ]
            }]
        }))
        .unwrap()
    }

    #[test]
    fn recorded_macro_step_keeps_every_value_as_constant_in_order() {
        let step = macro_step(&sample_ran());
        let Step::Macro(m) = step else {
            panic!("expected macro step");
        };
        assert_eq!(m.select, SelectMode::Macro);
        let fields = &m.dialogs[0].fields;
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0].name, "tags");
        assert_eq!(fields[0].mode, FieldMode::Constant);
        assert_eq!(fields[0].value, json!("\\blur2"));
        assert_eq!(fields[0].title.as_deref(), Some("Tags to add"));
        assert_eq!(fields[2].title.as_deref(), Some("Keep"));
        assert_eq!(fields[1].control.max, Some(9.0));
    }

    #[test]
    fn answer_gives_constants_and_asked_values_never_excluded_by_controls() {
        let Step::Macro(mut m) = macro_step(&sample_ran()) else {
            panic!("expected macro step");
        };
        let dlg = &mut m.dialogs[0];
        dlg.fields[0].mode = FieldMode::Ask;
        dlg.fields[1].mode = FieldMode::Exclude;

        let mut asked_vals = BTreeMap::new();
        asked_vals.insert("tags".to_owned(), json!("\\fs20"));
        let ans = answer(dlg, Some(&asked_vals));
        assert_eq!(
            ans.values,
            BTreeMap::from([
                ("flag".to_owned(), json!(true)),
                ("tags".to_owned(), json!("\\fs20")),
            ])
        );
        assert_eq!(ans.button, "Apply");
        assert_eq!(ans.key, None);
        assert_eq!(
            ans.controls,
            Some(vec![
                AnswerControl {
                    kind: "edit".to_owned(),
                    name: "tags".to_owned(),
                },
                AnswerControl {
                    kind: "intedit".to_owned(),
                    name: "count".to_owned(),
                },
                AnswerControl {
                    kind: "checkbox".to_owned(),
                    name: "flag".to_owned(),
                },
            ])
        );
        let empty = BTreeMap::new();
        assert_eq!(
            answer(dlg, Some(&empty)).values.get("tags"),
            Some(&json!("\\blur2"))
        );
    }

    #[test]
    fn asked_fields_are_listed_across_steps_with_ids_for_merged_dialog() {
        let mut chain = new_chain("Signs");
        let ran = sample_ran();
        let mut a = macro_step(&ran);
        let mut b = macro_step(&ran);
        if let Step::Macro(ref mut m) = a {
            m.dialogs[0].fields[1].mode = FieldMode::Ask;
        }
        if let Step::Macro(ref mut m) = b {
            m.dialogs[0].fields[0].mode = FieldMode::Ask;
        }
        chain.steps = vec![a, command_step("EDIT_LINE_DUPLICATE", Some("Duplicate")), b];
        let found = asked(&chain);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id, "s1-d1-count");
        assert_eq!(found[1].id, "s3-d1-tags");
    }

    #[test]
    fn learning_keeps_modes_and_values_and_excludes_unnamed_import_fields() {
        let mut step = MacroStep {
            file: None,
            macro_name: "Fade".to_owned(),
            select: SelectMode::Macro,
            show: false,
            learn: true,
            missing: false,
            dialogs: vec![Dialog {
                key: None,
                partial: true,
                button: "Apply".to_owned(),
                controls: vec![],
                fields: vec![Field {
                    name: "count".to_owned(),
                    kind: Some("intedit".to_owned()),
                    mode: FieldMode::Ask,
                    value: json!(5),
                    title: Some("How many".to_owned()),
                    control: Control::default(),
                }],
            }],
        };
        learn(&mut step, &sample_ran().dialogs);
        let d = &step.dialogs[0];
        assert_eq!(d.key.as_deref(), Some("0123456789abcdef"));
        assert!(!d.partial);
        assert!(!step.learn);
        assert_eq!(d.fields[0].name, "tags");
        assert_eq!(d.fields[0].mode, FieldMode::Exclude);
        assert_eq!(d.fields[1].mode, FieldMode::Ask);
        assert_eq!(d.fields[1].value, json!(5));
        assert_eq!(d.fields[1].title.as_deref(), Some("How many"));
        assert_eq!(answer(d, None).controls.unwrap().len(), 3);
    }

    #[test]
    fn validate_names_whats_wrong_with_a_stored_chain() {
        let mut ok_chain = new_chain("x");
        ok_chain.steps.push(macro_step(&sample_ran()));
        assert!(validate(&ok_chain).is_ok());

        let bad_sel = json!({
            "name": "x",
            "steps": [{ "kind": "macro", "macro": "m", "select": "sideways" }]
        });
        assert_eq!(
            validate_value(&bad_sel),
            Err("step 1: unknown selection mode".to_owned())
        );

        let no_name = json!({ "steps": [] });
        assert_eq!(
            validate_value(&no_name),
            Err("a chain needs a name".to_owned())
        );
    }
}
