use crate::host::{DocumentLine, ReplayHost, RunMacroParams, Selection, Translate};
use crate::model::{self, AskedField, Chain, Field, SelectMode, Step, json_to_f64, value_display};
use crate::view::TreeBuilder;
use hikari_plugin_api::ui::{
    CheckWidget, DialogButton, DialogSpec, NumberWidget, OptionItem, SelectWidget, TextWidget,
    WidgetKind, WidgetNode,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayReport {
    pub outcome: Outcome,
    pub learned: bool,
    pub step: Option<usize>,
    pub message: Option<String>,
    pub steps: usize,
}

pub fn field_widget(id: &str, f: &Field) -> WidgetNode {
    let c = &f.control;
    let title = f.display_title().to_owned();
    let tooltip = c
        .hint
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let kind = match f.kind.as_deref() {
        Some(k @ ("intedit" | "floatedit")) => WidgetKind::Number(NumberWidget {
            value: json_to_f64(&f.value).unwrap_or(0.0),
            minimum: c.min,
            maximum: c.max,
            step: if k == "floatedit" {
                c.step.filter(|&s| s > 0.0)
            } else {
                None
            },
            decimals: Some(if k == "intedit" { 0 } else { 3 }),
            unit: None,
            label: Some(title),
        }),
        Some("checkbox") => WidgetKind::Check(CheckWidget {
            text: title,
            value: f.value == Value::Bool(true),
        }),
        Some("dropdown") if c.items.as_ref().is_some_and(|items| !items.is_empty()) => {
            let options = c
                .items
                .as_ref()
                .map(|items| {
                    items
                        .iter()
                        .map(|s| OptionItem {
                            value: s.clone(),
                            label: s.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            WidgetKind::Dropdown(SelectWidget {
                options,
                value: Some(value_display(&f.value)),
                label: Some(title),
            })
        }
        Some("textbox") => WidgetKind::Text(TextWidget {
            value: value_display(&f.value),
            placeholder: None,
            label: Some(title),
            multiline_rows: Some(3),
        }),
        _ => WidgetKind::Text(TextWidget {
            value: value_display(&f.value),
            placeholder: None,
            label: Some(title),
            multiline_rows: None,
        }),
    };
    WidgetNode {
        id: Some(id.to_owned()),
        name: None,
        tooltip,
        disabled: false,
        grow: false,
        kind,
    }
}

pub fn dialog_spec(chain: &Chain, t: &dyn Translate) -> Option<(DialogSpec, Vec<AskedField>)> {
    let asked = model::asked(chain);
    if asked.is_empty() {
        return None;
    }
    let mut b = TreeBuilder::default();
    let mut group_order: Vec<usize> = Vec::new();
    let mut group_children: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for entry in &asked {
        let list = group_children.entry(entry.step).or_insert_with(|| {
            group_order.push(entry.step);
            Vec::new()
        });
        list.push(b.push(field_widget(&entry.id, &entry.field)));
    }
    let mut groups = Vec::with_capacity(group_order.len());
    for step_num in group_order {
        let step = &chain.steps[step_num - 1];
        let step_str = step_num.to_string();
        let children = group_children.remove(&step_num).unwrap_or_default();
        groups.push(b.group(t.t("step_title", &[&step_str, step.title()]), children));
    }
    let root = b.column(groups);
    let spec = DialogSpec {
        title: chain.name.clone(),
        body: b.finish(root),
        buttons: vec![
            DialogButton {
                id: "run".to_owned(),
                text: t.t("run", &[]),
                style: Some("primary".to_owned()),
            },
            DialogButton {
                id: "cancel".to_owned(),
                text: t.t("cancel", &[]),
                style: None,
            },
        ],
        width: None,
        height: None,
    };
    Some((spec, asked))
}

fn snapshot(lines: &[DocumentLine]) -> HashMap<u64, BTreeMap<String, Value>> {
    lines.iter().map(|l| (l.id, l.fields.clone())).collect()
}

fn changed_since(
    before: &HashMap<u64, BTreeMap<String, Value>>,
    lines: &[DocumentLine],
) -> Vec<u64> {
    lines
        .iter()
        .filter(|l| before.get(&l.id) != Some(&l.fields))
        .map(|l| l.id)
        .collect()
}

fn still_there(ids: &[u64], lines: &[DocumentLine]) -> Vec<u64> {
    let present: HashSet<u64> = lines.iter().map(|l| l.id).collect();
    ids.iter()
        .copied()
        .filter(|id| present.contains(id))
        .collect()
}

type StepDialogValues = BTreeMap<usize, BTreeMap<String, Value>>;

fn run_step(
    step: &mut Step,
    values: Option<&StepDialogValues>,
    host: &mut dyn ReplayHost,
) -> (bool, Option<String>, bool) {
    match step {
        Step::Command(cmd) => match host.run_command(&cmd.command) {
            Ok(()) => (true, None, false),
            Err(msg) => (false, Some(msg), false),
        },
        Step::Macro(m) => {
            let answers = m
                .dialogs
                .iter()
                .enumerate()
                .map(|(d_idx, dlg)| {
                    let d = d_idx + 1;
                    model::answer(dlg, values.and_then(|v| v.get(&d)))
                })
                .collect();
            let params = RunMacroParams {
                file: m.file.clone(),
                macro_name: m.macro_name.clone(),
                answers,
                show: if m.show { "prefilled" } else { "never" },
            };
            let result = match host.run_macro(&params) {
                Ok(r) => r,
                Err(msg) => return (false, Some(msg), false),
            };
            let applied = result.outcome == "applied";
            let mut learned = false;
            if applied
                && m.learn
                && let Some(ran_dialogs) = &result.dialogs
            {
                model::learn(m, ran_dialogs);
                learned = true;
            }
            let trimmed = result.message.trim_end();
            let message = if trimmed.is_empty() {
                result.outcome
            } else {
                trimmed.to_owned()
            };
            (applied, Some(message), learned)
        }
    }
}

fn select_after(
    mode: SelectMode,
    before_sel: &Selection,
    before_lines: Option<&HashMap<u64, BTreeMap<String, Value>>>,
    host: &mut dyn ReplayHost,
) {
    match mode {
        SelectMode::Keep => {
            let lines = host.lines();
            let kept = still_there(&before_sel.selected, &lines);
            host.select(&kept, before_sel.active);
        }
        SelectMode::Changed => {
            if let Some(before) = before_lines {
                let lines = host.lines();
                let ids = changed_since(before, &lines);
                if !ids.is_empty() {
                    host.select(&ids, Some(ids[0]));
                }
            }
        }
        SelectMode::Macro => {}
    }
}

pub fn run(chain: &mut Chain, host: &mut dyn ReplayHost) -> ReplayReport {
    let mut values: BTreeMap<usize, StepDialogValues> = BTreeMap::new();
    if let Some((spec, asked)) = dialog_spec(chain, host) {
        let (button, answered) = host.ask_replay(&spec);
        if button.as_deref() != Some("run") {
            return ReplayReport {
                outcome: Outcome::Cancelled,
                learned: false,
                step: None,
                message: None,
                steps: 0,
            };
        }
        for entry in asked {
            if let Some(v) = answered.get(&entry.id)
                && !v.is_null()
            {
                values
                    .entry(entry.step)
                    .or_default()
                    .entry(entry.dialog)
                    .or_default()
                    .insert(entry.field.name.clone(), v.clone());
            }
        }
    }

    let mut report = ReplayReport {
        outcome: Outcome::Applied,
        learned: false,
        step: None,
        message: None,
        steps: 0,
    };
    let count = chain.steps.len();
    let job_title = host.t("job_title", &[&chain.name]);
    let job_id = host.job_begin(&job_title);
    host.group_begin(&chain.name);
    for (idx, step) in chain.steps.iter_mut().enumerate() {
        let step_num = idx + 1;
        if host.job_cancelled(job_id) {
            report.outcome = Outcome::Cancelled;
            report.step = Some(step_num);
            break;
        }
        let step_str = step_num.to_string();
        let count_str = count.to_string();
        let progress_text = host.t("job_step", &[&step_str, &count_str, step.title()]);
        host.job_progress(job_id, idx as f64 / count as f64, &progress_text);

        let before_sel = host.selection();
        let before_lines = if step.select() == SelectMode::Changed {
            let lines = host.lines();
            Some(snapshot(&lines))
        } else {
            None
        };
        let (ok, message, learned) = run_step(step, values.get(&step_num), host);
        report.learned |= learned;
        if !ok {
            report.outcome = Outcome::Failed;
            report.step = Some(step_num);
            report.message = message;
            break;
        }
        select_after(step.select(), &before_sel, before_lines.as_ref(), host);
    }
    report.steps = host.group_end();
    report
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::host::RunMacroResult;
    use crate::model::{
        AnswerControl, Control, DialogAnswer, FieldMode, MacroRanEvent, RanDialog, command_step,
        macro_step, new_chain,
    };
    use crate::view::test_helpers::{assert_valid_tree, find};
    use serde_json::json;

    pub struct FakeTranslator;

    impl Translate for FakeTranslator {
        fn t(&self, key: &str, args: &[&str]) -> String {
            if args.is_empty() {
                key.to_owned()
            } else {
                format!("{key}({})", args.join(","))
            }
        }
    }

    pub struct FakeLine {
        pub id: u64,
        pub text: String,
    }

    type MacroHandler = Box<dyn FnMut(&mut FakeWorld, &[DialogAnswer]) -> &'static str>;
    type CommandHandler = Box<dyn FnMut(&mut FakeWorld)>;

    pub struct FakeWorld {
        pub lines: Vec<FakeLine>,
        pub sel: Selection,
        pub next_id: u64,
    }

    impl FakeWorld {
        pub fn add(&mut self, text: &str) -> u64 {
            let id = self.next_id;
            self.next_id += 1;
            self.lines.push(FakeLine {
                id,
                text: text.to_owned(),
            });
            id
        }
    }

    pub struct FakeHost {
        pub world: FakeWorld,
        pub log: Vec<String>,
        pub macros: HashMap<String, MacroHandler>,
        pub commands: HashMap<String, CommandHandler>,
        pub answer: (Option<String>, BTreeMap<String, Value>),
        pub asked: Option<DialogSpec>,
        pub groups: Vec<String>,
        pub requests: Vec<RunMacroParams>,
        pub dialogs: HashMap<String, Vec<RanDialog>>,
        pub failure: Option<String>,
        pub job_title: Option<String>,
        pub cancel_at: Option<usize>,
        group_open: Option<(String, usize)>,
    }

    impl FakeHost {
        pub fn new(texts: &[&str]) -> Self {
            let mut world = FakeWorld {
                lines: Vec::new(),
                sel: Selection::default(),
                next_id: 1,
            };
            for text in texts {
                world.add(text);
            }
            Self {
                world,
                log: Vec::new(),
                macros: HashMap::new(),
                commands: HashMap::new(),
                answer: (Some("run".to_owned()), BTreeMap::new()),
                asked: None,
                groups: Vec::new(),
                requests: Vec::new(),
                dialogs: HashMap::new(),
                failure: None,
                job_title: None,
                cancel_at: None,
                group_open: None,
            }
        }

        pub fn add_macro<F>(&mut self, name: &str, f: F)
        where
            F: FnMut(&mut FakeWorld, &[DialogAnswer]) -> &'static str + 'static,
        {
            self.macros.insert(name.to_owned(), Box::new(f));
        }

        pub fn add_noop_macro(&mut self, name: &str) {
            self.add_macro(name, |_, _| "applied");
        }

        pub fn add_command<F>(&mut self, id: &str, f: F)
        where
            F: FnMut(&mut FakeWorld) + 'static,
        {
            self.commands.insert(id.to_owned(), Box::new(f));
        }

        fn ran_count(&self) -> usize {
            self.log.iter().filter(|e| e.starts_with("ran ")).count()
        }
    }

    impl Translate for FakeHost {
        fn t(&self, key: &str, args: &[&str]) -> String {
            FakeTranslator.t(key, args)
        }
    }

    impl ReplayHost for FakeHost {
        fn lines(&mut self) -> Vec<DocumentLine> {
            self.world
                .lines
                .iter()
                .map(|l| DocumentLine {
                    id: l.id,
                    fields: BTreeMap::from([
                        ("id".to_owned(), json!(l.id)),
                        ("text".to_owned(), json!(l.text)),
                    ]),
                })
                .collect()
        }

        fn selection(&mut self) -> Selection {
            self.world.sel.clone()
        }

        fn select(&mut self, selected: &[u64], active: Option<u64>) {
            let joined = selected
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            self.log.push(format!("select {joined}"));
            self.world.sel = Selection {
                selected: selected.to_vec(),
                active,
            };
        }

        fn ask_replay(&mut self, spec: &DialogSpec) -> (Option<String>, BTreeMap<String, Value>) {
            self.asked = Some(spec.clone());
            self.answer.clone()
        }

        fn group_begin(&mut self, name: &str) {
            self.group_open = Some((name.to_owned(), self.log.len()));
        }

        fn group_end(&mut self) -> usize {
            let Some((name, before)) = self.group_open.take() else {
                return 0;
            };
            self.groups.push(name);
            self.log[before..]
                .iter()
                .filter(|e| e.starts_with("ran "))
                .count()
        }

        fn run_macro(&mut self, params: &RunMacroParams) -> Result<RunMacroResult, String> {
            self.requests.push(params.clone());
            let Some(mut handler) = self.macros.remove(&params.macro_name) else {
                return Err("No loaded macro".to_owned());
            };
            let outcome = handler(&mut self.world, &params.answers);
            self.macros.insert(params.macro_name.clone(), handler);
            if outcome == "applied" {
                self.log.push(format!("ran {}", params.macro_name));
            }
            Ok(RunMacroResult {
                outcome: outcome.to_owned(),
                message: if outcome == "applied" {
                    String::new()
                } else {
                    self.failure
                        .clone()
                        .unwrap_or_else(|| "it broke".to_owned())
                },
                log: String::new(),
                dialogs: self.dialogs.get(&params.macro_name).cloned(),
            })
        }

        fn run_command(&mut self, command: &str) -> Result<(), String> {
            let Some(mut handler) = self.commands.remove(command) else {
                return Err("Not now".to_owned());
            };
            handler(&mut self.world);
            self.commands.insert(command.to_owned(), handler);
            self.log.push(format!("ran {command}"));
            Ok(())
        }

        fn job_begin(&mut self, title: &str) -> Option<u64> {
            self.job_title = Some(title.to_owned());
            Some(1)
        }

        fn job_progress(&mut self, _id: Option<u64>, _fraction: f64, text: &str) {
            self.log.push(format!("progress {text}"));
        }

        fn job_cancelled(&mut self, _id: Option<u64>) -> bool {
            self.cancel_at
                .is_some_and(|at| self.groups.is_empty() && self.ran_count() >= at)
        }
    }

    fn make_step(macro_name: &str, fields: Vec<Field>, select: SelectMode) -> Step {
        let mut s = macro_step(&MacroRanEvent {
            ok: true,
            file: Some("f.lua".to_owned()),
            macro_name: macro_name.to_owned(),
            outcome: None,
            dialogs: vec![RanDialog {
                key: Some("0123456789abcdef".to_owned()),
                button: Some("OK".to_owned()),
                values: BTreeMap::new(),
                controls: Vec::new(),
            }],
        });
        if let Step::Macro(ref mut m) = s {
            m.select = select;
            m.dialogs[0].controls = fields
                .iter()
                .map(|f| Control {
                    name: f.name.clone(),
                    kind: f.kind.clone().unwrap_or_default(),
                    ..Control::default()
                })
                .collect();
            m.dialogs[0].fields = fields;
        }
        s
    }

    fn make_field(
        name: &str,
        kind: &str,
        mode: FieldMode,
        value: Value,
        control: Control,
    ) -> Field {
        Field {
            name: name.to_owned(),
            kind: Some(kind.to_owned()),
            mode,
            value,
            title: Some(name.to_owned()),
            control,
        }
    }

    fn suffix(world: &mut FakeWorld, answers: &[DialogAnswer]) -> &'static str {
        let tag = answers[0]
            .values
            .get("tag")
            .and_then(Value::as_str)
            .unwrap_or("");
        let only = world.sel.selected.first().copied();
        for l in &mut world.lines {
            if only.is_none() || only == Some(l.id) {
                l.text.push_str(tag);
            }
        }
        "applied"
    }

    #[test]
    fn chain_without_ask_fields_runs_without_dialog_as_one_group() {
        let mut host = FakeHost::new(&["a", "b"]);
        host.add_macro("Tag", suffix);
        host.add_command("EDIT_LINE_DUPLICATE", |w| {
            w.add("dup");
        });
        let mut chain = new_chain("Signs");
        chain.steps = vec![
            make_step(
                "Tag",
                vec![make_field(
                    "tag",
                    "edit",
                    FieldMode::Constant,
                    json!("!"),
                    Control::default(),
                )],
                SelectMode::Macro,
            ),
            command_step("EDIT_LINE_DUPLICATE", Some("Duplicate")),
            make_step(
                "Tag",
                vec![make_field(
                    "tag",
                    "edit",
                    FieldMode::Exclude,
                    json!("?"),
                    Control::default(),
                )],
                SelectMode::Macro,
            ),
        ];
        let report = run(&mut chain, &mut host);
        assert_eq!(report.outcome, Outcome::Applied);
        assert_eq!(report.steps, 3);
        assert!(host.asked.is_none());
        assert_eq!(host.groups, vec!["Signs"]);
        assert_eq!(
            host.requests[0].answers[0],
            DialogAnswer {
                values: BTreeMap::from([("tag".to_owned(), json!("!"))]),
                button: "OK".to_owned(),
                controls: Some(vec![AnswerControl {
                    kind: "edit".to_owned(),
                    name: "tag".to_owned(),
                }]),
                key: None,
            }
        );
        assert_eq!(host.requests[0].show, "never");
        assert!(host.requests[1].answers[0].values.is_empty());
        assert_eq!(host.world.lines[0].text, "a!");
        assert_eq!(host.job_title.as_deref(), Some("job_title(Signs)"));
        assert_eq!(host.log[0], "progress job_step(1,3,Tag)");
    }

    #[test]
    fn ask_fields_share_one_dialog_grouped_by_step_and_route_answers() {
        let mut host = FakeHost::new(&["a"]);
        host.add_macro("Tag", suffix);
        host.add_noop_macro("Count");
        let mut chain = new_chain("Signs");
        chain.steps = vec![
            make_step(
                "Tag",
                vec![
                    make_field(
                        "tag",
                        "edit",
                        FieldMode::Ask,
                        json!("!"),
                        Control::default(),
                    ),
                    make_field(
                        "on",
                        "checkbox",
                        FieldMode::Ask,
                        json!(true),
                        Control::default(),
                    ),
                ],
                SelectMode::Macro,
            ),
            make_step(
                "Count",
                vec![
                    make_field(
                        "n",
                        "intedit",
                        FieldMode::Ask,
                        json!(2),
                        Control {
                            min: Some(0.0),
                            max: Some(9.0),
                            hint: Some("How many".to_owned()),
                            ..Control::default()
                        },
                    ),
                    make_field(
                        "mode",
                        "dropdown",
                        FieldMode::Ask,
                        json!("fast"),
                        Control {
                            items: Some(vec!["fast".to_owned(), "slow".to_owned()]),
                            ..Control::default()
                        },
                    ),
                ],
                SelectMode::Macro,
            ),
        ];
        host.answer = (
            Some("run".to_owned()),
            BTreeMap::from([
                ("s1-d1-tag".to_owned(), json!("?")),
                ("s2-d1-n".to_owned(), json!(7)),
            ]),
        );
        assert_eq!(run(&mut chain, &mut host).outcome, Outcome::Applied);
        let asked = host.asked.as_ref().unwrap();
        assert_valid_tree(&asked.body);
        let WidgetKind::Column(groups) = &asked.body.nodes[asked.body.root as usize].kind else {
            panic!("expected column");
        };
        assert_eq!(groups.len(), 2);
        let WidgetKind::Group(g1) = &asked.body.nodes[groups[0] as usize].kind else {
            panic!("expected group");
        };
        assert_eq!(g1.title, "step_title(1,Tag)");
        let WidgetKind::Text(tag_w) = &find(&asked.body, "s1-d1-tag").unwrap().kind else {
            panic!("expected text");
        };
        assert_eq!(tag_w.label.as_deref(), Some("tag"));
        assert_eq!(tag_w.value, "!");
        let WidgetKind::Check(on_w) = &find(&asked.body, "s1-d1-on").unwrap().kind else {
            panic!("expected check");
        };
        assert_eq!(on_w.text, "on");
        assert!(on_w.value);
        let n_node = find(&asked.body, "s2-d1-n").unwrap();
        assert_eq!(n_node.tooltip.as_deref(), Some("How many"));
        let WidgetKind::Number(n_w) = &n_node.kind else {
            panic!("expected number");
        };
        assert_eq!(n_w.value, 2.0);
        assert_eq!(n_w.minimum, Some(0.0));
        assert_eq!(n_w.maximum, Some(9.0));
        assert_eq!(n_w.decimals, Some(0));
        let WidgetKind::Dropdown(mode_w) = &find(&asked.body, "s2-d1-mode").unwrap().kind else {
            panic!("expected dropdown");
        };
        let labels: Vec<&str> = mode_w.options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(labels, vec!["fast", "slow"]);
        assert_eq!(
            host.requests[0].answers[0].values,
            BTreeMap::from([
                ("on".to_owned(), json!(true)),
                ("tag".to_owned(), json!("?"))
            ])
        );
        assert_eq!(
            host.requests[1].answers[0].values,
            BTreeMap::from([
                ("mode".to_owned(), json!("fast")),
                ("n".to_owned(), json!(7))
            ])
        );
        assert_eq!(asked.buttons[0].id, "run");
    }

    #[test]
    fn cancelling_merged_dialog_runs_nothing() {
        let mut host = FakeHost::new(&["a"]);
        host.add_macro("Tag", suffix);
        let mut chain = new_chain("Signs");
        chain.steps = vec![make_step(
            "Tag",
            vec![make_field(
                "tag",
                "edit",
                FieldMode::Ask,
                json!("!"),
                Control::default(),
            )],
            SelectMode::Macro,
        )];
        host.answer = (Some("cancel".to_owned()), BTreeMap::new());
        let report = run(&mut chain, &mut host);
        assert_eq!(report.outcome, Outcome::Cancelled);
        assert!(host.requests.is_empty());
        assert!(host.groups.is_empty());
    }

    #[test]
    fn failing_step_stops_chain_and_says_which() {
        let mut host = FakeHost::new(&["a"]);
        host.add_macro("Tag", suffix);
        host.add_macro("Break", |_, _| "failed");
        let mut chain = new_chain("Signs");
        chain.steps = vec![
            make_step("Tag", vec![], SelectMode::Macro),
            make_step("Break", vec![], SelectMode::Macro),
            make_step("Tag", vec![], SelectMode::Macro),
        ];
        let report = run(&mut chain, &mut host);
        assert_eq!(report.outcome, Outcome::Failed);
        assert_eq!(report.step, Some(2));
        assert_eq!(report.message.as_deref(), Some("it broke"));
        assert_eq!(report.steps, 1);
        assert_eq!(host.requests.len(), 2);

        chain.steps = vec![make_step("Missing", vec![], SelectMode::Macro)];
        assert_eq!(
            run(&mut chain, &mut host).message.as_deref(),
            Some("No loaded macro")
        );
    }

    #[test]
    fn each_step_selection_mode_sets_what_next_step_works_on() {
        let mut host = FakeHost::new(&["a", "b", "c"]);
        host.world.sel = Selection {
            selected: vec![2],
            active: Some(2),
        };
        host.add_macro("Grow", |w, _| {
            w.add("new");
            w.lines[0].text = "A".to_owned();
            w.sel = Selection {
                selected: vec![3],
                active: Some(3),
            };
            "applied"
        });
        let mut chain = new_chain("Sel");
        chain.steps = vec![
            make_step("Grow", vec![], SelectMode::Keep),
            make_step("Grow", vec![], SelectMode::Changed),
            make_step("Grow", vec![], SelectMode::Macro),
        ];
        run(&mut chain, &mut host);
        assert_eq!(
            host.log,
            vec![
                "progress job_step(1,3,Grow)",
                "ran Grow",
                "select 2",
                "progress job_step(2,3,Grow)",
                "ran Grow",
                "select 5",
                "progress job_step(3,3,Grow)",
                "ran Grow",
            ]
        );
        assert_eq!(host.world.sel.selected, vec![3]);
    }

    #[test]
    fn failed_macro_message_trims_trailing_blank_lines() {
        let mut host = FakeHost::new(&["a"]);
        host.add_macro("Fail", |_, _| "failed");
        host.failure = Some("boom\n\n".to_owned());
        let mut chain = new_chain("Signs");
        chain.steps = vec![make_step("Fail", vec![], SelectMode::Macro)];
        assert_eq!(run(&mut chain, &mut host).message.as_deref(), Some("boom"));
    }

    #[test]
    fn chain_can_be_stopped_between_steps_from_job_card() {
        let mut host = FakeHost::new(&["a"]);
        host.add_macro("Tag", suffix);
        host.cancel_at = Some(1);
        let mut chain = new_chain("Signs");
        chain.steps = vec![
            make_step("Tag", vec![], SelectMode::Macro),
            make_step("Tag", vec![], SelectMode::Macro),
        ];
        let report = run(&mut chain, &mut host);
        assert_eq!(report.outcome, Outcome::Cancelled);
        assert_eq!(report.step, Some(2));
    }

    fn ran_dialog(key: &str, name: &str, value: i64) -> Vec<RanDialog> {
        vec![RanDialog {
            key: Some(key.to_owned()),
            button: Some("OK".to_owned()),
            values: BTreeMap::from([(name.to_owned(), json!(value))]),
            controls: vec![Control {
                name: name.to_owned(),
                kind: "intedit".to_owned(),
                ..Control::default()
            }],
        }]
    }

    #[test]
    fn learning_steps_learn_dialogs_from_own_run_and_empty_keeps_learning() {
        let mut host = FakeHost::new(&["a"]);
        host.add_noop_macro("Fade");
        host.add_noop_macro("Glow");
        host.add_noop_macro("Blur");
        host.dialogs
            .insert("Fade".to_owned(), ran_dialog("fedcba9876543210", "ms", 250));
        host.dialogs
            .insert("Glow".to_owned(), ran_dialog("0123456789abcdef", "blur", 3));
        let mut chain = new_chain("Signs");
        chain.steps = vec![
            make_step("Fade", vec![], SelectMode::Macro),
            make_step("Glow", vec![], SelectMode::Macro),
            make_step("Blur", vec![], SelectMode::Macro),
        ];
        for s in &mut chain.steps {
            if let Step::Macro(m) = s {
                m.learn = true;
            }
        }
        let report = run(&mut chain, &mut host);
        assert_eq!(report.outcome, Outcome::Applied);
        assert!(report.learned);
        let Step::Macro(ref s1) = chain.steps[0] else {
            panic!("expected macro");
        };
        let Step::Macro(ref s2) = chain.steps[1] else {
            panic!("expected macro");
        };
        let Step::Macro(ref s3) = chain.steps[2] else {
            panic!("expected macro");
        };
        assert!(!s1.learn);
        assert_eq!(s1.dialogs[0].key.as_deref(), Some("fedcba9876543210"));
        assert!(!s2.learn);
        assert_eq!(s2.dialogs[0].fields[0].value, json!(3));
        assert!(s3.learn);
    }

    #[test]
    fn non_learning_step_keeps_dialogs_whatever_run_gives() {
        let mut host = FakeHost::new(&["a"]);
        host.add_noop_macro("Fade");
        host.dialogs
            .insert("Fade".to_owned(), ran_dialog("fedcba9876543210", "ms", 250));
        let mut chain = new_chain("Signs");
        chain.steps = vec![make_step("Fade", vec![], SelectMode::Macro)];
        let report = run(&mut chain, &mut host);
        assert!(!report.learned);
        let Step::Macro(ref s1) = chain.steps[0] else {
            panic!("expected macro");
        };
        assert_eq!(s1.dialogs[0].key.as_deref(), Some("0123456789abcdef"));
    }
}
