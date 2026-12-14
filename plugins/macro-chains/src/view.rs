use crate::host::Translate;
use crate::model::{Chain, Dialog, FieldMode, SelectMode, Step};
use crate::replay;
use hikari_plugin_api::ui::{
    ButtonWidget, CheckWidget, EmptyWidget, GridWidget, GroupWidget, IconButtonWidget, LabelWidget,
    ListRow, ListWidget, OptionItem, SelectWidget, TextWidget, WidgetKind, WidgetNode, WidgetTree,
};
use std::collections::HashSet;

pub const SLOTS: u8 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub chain: String,
    pub step: usize,
    pub message: String,
    pub steps: usize,
}

#[derive(Clone, Debug, Default)]
pub struct LibraryState<'a> {
    pub selected: Option<&'a str>,
    pub notice: Option<&'a Notice>,
}

#[derive(Default)]
pub struct TreeBuilder {
    nodes: Vec<WidgetNode>,
}

impl TreeBuilder {
    pub fn push(&mut self, node: WidgetNode) -> u32 {
        let idx = self.nodes.len() as u32;
        self.nodes.push(node);
        idx
    }

    pub fn node(&mut self, kind: WidgetKind) -> u32 {
        self.push(WidgetNode {
            id: None,
            name: None,
            tooltip: None,
            disabled: false,
            grow: false,
            kind,
        })
    }

    pub fn label(
        &mut self,
        id: Option<&str>,
        text: impl Into<String>,
        style: Option<&str>,
        wrap: bool,
    ) -> u32 {
        self.push(WidgetNode {
            id: id.map(str::to_owned),
            name: None,
            tooltip: None,
            disabled: false,
            grow: false,
            kind: WidgetKind::Label(LabelWidget {
                text: text.into(),
                style: style.map(str::to_owned),
                wrap,
            }),
        })
    }

    pub fn button(
        &mut self,
        id: &str,
        text: impl Into<String>,
        style: Option<&str>,
        disabled: bool,
    ) -> u32 {
        self.push(WidgetNode {
            id: Some(id.to_owned()),
            name: None,
            tooltip: None,
            disabled,
            grow: false,
            kind: WidgetKind::Button(ButtonWidget {
                text: text.into(),
                style: style.map(str::to_owned),
                icon: None,
            }),
        })
    }

    pub fn icon_button(
        &mut self,
        id: &str,
        icon: &str,
        name: impl Into<String>,
        disabled: bool,
    ) -> u32 {
        self.push(WidgetNode {
            id: Some(id.to_owned()),
            name: None,
            tooltip: None,
            disabled,
            grow: false,
            kind: WidgetKind::IconButton(IconButtonWidget {
                icon: icon.to_owned(),
                name: name.into(),
                checked: false,
            }),
        })
    }

    pub fn row(&mut self, children: Vec<u32>) -> u32 {
        self.node(WidgetKind::Row(children))
    }

    pub fn column(&mut self, children: Vec<u32>) -> u32 {
        self.node(WidgetKind::Column(children))
    }

    pub fn group(&mut self, title: impl Into<String>, children: Vec<u32>) -> u32 {
        self.node(WidgetKind::Group(GroupWidget {
            title: title.into(),
            children,
        }))
    }

    pub fn grid(&mut self, columns: u32, children: Vec<u32>) -> u32 {
        self.node(WidgetKind::Grid(GridWidget { columns, children }))
    }

    pub fn finish(self, root: u32) -> WidgetTree {
        WidgetTree {
            nodes: self.nodes,
            root,
            menu: Vec::new(),
            drop: false,
        }
    }
}

pub fn row_id(index_one_based: usize) -> String {
    format!("c{index_one_based}")
}

pub fn row_index(id: &str) -> Option<usize> {
    id.strip_prefix('c')?
        .parse::<usize>()
        .ok()
        .filter(|&n| n >= 1)
}

fn asks(step: &Step) -> usize {
    step.dialogs()
        .iter()
        .flat_map(|d| d.fields.iter())
        .filter(|f| f.mode == FieldMode::Ask)
        .count()
}

pub fn missing<'a>(chain: &'a Chain, loaded: &HashSet<String>) -> Option<&'a str> {
    for step in &chain.steps {
        if let Step::Macro(m) = step
            && !loaded.contains(&m.macro_name)
        {
            return Some(&m.macro_name);
        }
    }
    None
}

fn chain_row(
    index_one_based: usize,
    chain: &Chain,
    loaded: &HashSet<String>,
    t: &dyn Translate,
) -> ListRow {
    let step_count = chain.steps.len().to_string();
    let mut parts = vec![t.t("steps", &[&step_count])];
    let mut n_asks = 0usize;
    let mut learns = false;
    for step in &chain.steps {
        n_asks += asks(step);
        if let Step::Macro(m) = step {
            learns |= m.learn;
        }
    }
    if n_asks > 0 {
        let s = n_asks.to_string();
        parts.push(t.t("asks", &[&s]));
    }
    if let Some(slot) = chain.slot {
        let s = slot.to_string();
        parts.push(t.t("slot", &[&s]));
    }
    let gone = missing(chain, loaded);
    if let Some(name) = gone {
        parts.push(t.t("not_loaded", &[name]));
    } else if learns {
        parts.push(t.t("learns", &[]));
    }
    ListRow {
        id: row_id(index_one_based),
        text: chain.name.clone(),
        detail: Some(parts.join(" · ")),
        icon: gone.map(|_| "notice-warning".to_owned()),
    }
}

fn build_notice(b: &mut TreeBuilder, n: &Notice, chains: &[Chain], t: &dyn Translate) -> u32 {
    let step_title = chains
        .iter()
        .find(|c| c.name == n.chain)
        .and_then(|c| n.step.checked_sub(1).and_then(|i| c.steps.get(i)))
        .map_or("?", Step::title);
    let step_str = n.step.to_string();
    let mut text = t.t("stopped", &[&n.chain, &step_str, step_title, &n.message]);
    if n.steps > 0 {
        let steps_str = n.steps.to_string();
        text.push(' ');
        text.push_str(&t.t("undo_hint", &[&steps_str]));
    }
    let mut buttons = Vec::new();
    if n.steps > 0 {
        buttons.push(b.button("undo_chain", t.t("undo_chain", &[]), None, false));
    }
    buttons.push(b.button("show_log", t.t("show_log", &[]), None, false));
    let label = b.label(Some("notice"), text, None, true);
    let btn_row = b.row(buttons);
    b.group(t.t("stopped_title", &[]), vec![label, btn_row])
}

pub fn needs_newer(t: &dyn Translate) -> WidgetTree {
    let mut b = TreeBuilder::default();
    let empty = b.node(WidgetKind::Empty(EmptyWidget {
        text: t.t("needs_hikarisub", &[]),
    }));
    let root = b.column(vec![empty]);
    b.finish(root)
}

pub fn library(
    chains: &[Chain],
    state: &LibraryState<'_>,
    loaded: &HashSet<String>,
    t: &dyn Translate,
) -> WidgetTree {
    let none = state.selected.is_none();
    let mut b = TreeBuilder::default();
    let toolbar = {
        let rec = b.button("record", t.t("record", &[]), None, false);
        let run = b.icon_button("run", "run-script", t.t("run", &[]), none);
        let edit = b.icon_button("edit", "edit", t.t("edit", &[]), none);
        let import = b.icon_button("import", "import", t.t("import", &[]), false);
        let del = b.icon_button("delete", "delete", t.t("delete", &[]), none);
        b.row(vec![rec, run, edit, import, del])
    };
    let mut children = vec![toolbar];
    if chains.is_empty() {
        children.push(b.node(WidgetKind::Empty(EmptyWidget {
            text: t.t("empty", &[]),
        })));
    } else {
        let mut rows = Vec::with_capacity(chains.len());
        let mut selected = None;
        for (idx, chain) in chains.iter().enumerate() {
            let row = chain_row(idx + 1, chain, loaded, t);
            if state.selected == Some(chain.name.as_str()) {
                selected = Some(row.id.clone());
            }
            rows.push(row);
        }
        children.push(b.push(WidgetNode {
            id: Some("chains".to_owned()),
            name: None,
            tooltip: None,
            disabled: false,
            grow: true,
            kind: WidgetKind::List(ListWidget {
                rows,
                selected,
                height: None,
            }),
        }));
    }
    if let Some(n) = state.notice {
        children.push(build_notice(&mut b, n, chains, t));
    }
    let footer = {
        let run_sel = b.button("run_selected", t.t("run", &[]), Some("primary"), none);
        let edit_sel = b.button("edit_selected", t.t("edit", &[]), None, none);
        b.row(vec![run_sel, edit_sel])
    };
    children.push(footer);
    let root = b.column(children);
    b.finish(root)
}

fn step_rows<F>(steps: &[Step], detail: F) -> Vec<ListRow>
where
    F: Fn(&Step) -> String,
{
    steps
        .iter()
        .enumerate()
        .map(|(idx, step)| ListRow {
            id: (idx + 1).to_string(),
            text: format!("{}. {}", idx + 1, step.title()),
            detail: Some(detail(step)),
            icon: Some(
                if step.is_macro() {
                    "automation"
                } else {
                    "hotkeys"
                }
                .to_owned(),
            ),
        })
        .collect()
}

pub fn recording(name: &str, steps: &[Step], t: &dyn Translate) -> WidgetTree {
    let mut b = TreeBuilder::default();
    let heading = b.label(None, t.t("recording", &[]), Some("heading"), false);
    let hint = b.label(None, t.t("recording_hint", &[]), Some("muted"), true);
    let rec_name = b.push(WidgetNode {
        id: Some("rec_name".to_owned()),
        name: None,
        tooltip: None,
        disabled: false,
        grow: false,
        kind: WidgetKind::Text(TextWidget {
            value: name.to_owned(),
            placeholder: None,
            label: Some(t.t("name", &[])),
            multiline_rows: None,
        }),
    });
    let rows = step_rows(steps, |step| match step {
        Step::Command(_) => t.t("command", &[]),
        Step::Macro(m) => {
            let n = m.dialogs.len();
            if n == 0 {
                t.t("no_dialog", &[])
            } else {
                let s = n.to_string();
                t.t("dialogs", &[&s])
            }
        }
    });
    let rec_steps = b.push(WidgetNode {
        id: Some("rec_steps".to_owned()),
        name: None,
        tooltip: None,
        disabled: false,
        grow: true,
        kind: WidgetKind::List(ListWidget {
            rows,
            selected: None,
            height: None,
        }),
    });
    let stop = b.button("stop", t.t("stop_save", &[]), Some("primary"), false);
    let discard = b.button("discard", t.t("discard", &[]), Some("danger"), false);
    let actions = b.row(vec![stop, discard]);
    let root = b.column(vec![heading, hint, rec_name, rec_steps, actions]);
    b.finish(root)
}

fn mode_options(t: &dyn Translate) -> Vec<OptionItem> {
    FieldMode::ALL
        .iter()
        .map(|m| OptionItem {
            value: m.as_str().to_owned(),
            label: t.t(&format!("mode_{}", m.as_str()), &[]),
        })
        .collect()
}

fn select_options(t: &dyn Translate) -> Vec<OptionItem> {
    SelectMode::ALL
        .iter()
        .map(|m| OptionItem {
            value: m.as_str().to_owned(),
            label: t.t(&format!("select_{}", m.as_str()), &[]),
        })
        .collect()
}

fn build_dialog_group(b: &mut TreeBuilder, d: usize, dialog: &Dialog, t: &dyn Translate) -> u32 {
    let mut cells = Vec::new();
    for (f_idx, field) in dialog.fields.iter().enumerate() {
        let f = f_idx + 1;
        let id = format!("{d}:{f}");
        let title = field.display_title().to_owned();
        let mut value_node = replay::field_widget(&format!("value:{id}"), field);
        value_node.name = Some(title.clone());
        value_node.disabled = field.mode == FieldMode::Exclude;
        match &mut value_node.kind {
            WidgetKind::Text(w) => w.label = None,
            WidgetKind::Number(w) => w.label = None,
            WidgetKind::Dropdown(w) => w.label = None,
            WidgetKind::Check(w) => w.text.clear(),
            _ => {}
        }
        let lbl = b.label(None, title.clone(), None, false);
        let choice = b.push(WidgetNode {
            id: Some(format!("mode:{id}")),
            name: Some(title),
            tooltip: None,
            disabled: false,
            grow: false,
            kind: WidgetKind::Choice(SelectWidget {
                options: mode_options(t),
                value: Some(field.mode.as_str().to_owned()),
                label: None,
            }),
        });
        let val = b.push(value_node);
        cells.push(lbl);
        cells.push(choice);
        cells.push(val);
    }
    let body = if cells.is_empty() {
        b.label(None, t.t("no_fields", &[]), Some("muted"), false)
    } else {
        b.grid(3, cells)
    };
    let d_str = d.to_string();
    let btn_label = if dialog.button.is_empty() {
        "?"
    } else {
        dialog.button.as_str()
    };
    b.group(t.t("dialog_title", &[&d_str, btn_label]), vec![body])
}

pub fn editor(draft: &Chain, at: usize, t: &dyn Translate) -> WidgetTree {
    let step = at.checked_sub(1).and_then(|i| draft.steps.get(i));
    let mut b = TreeBuilder::default();
    let name_field = b.push(WidgetNode {
        id: Some("name".to_owned()),
        name: None,
        tooltip: None,
        disabled: false,
        grow: false,
        kind: WidgetKind::Text(TextWidget {
            value: draft.name.clone(),
            placeholder: None,
            label: Some(t.t("name", &[])),
            multiline_rows: None,
        }),
    });
    let rows = step_rows(&draft.steps, |s| {
        let text = t.t(&format!("select_{}", s.select().as_str()), &[]);
        let n = asks(s);
        if n > 0 {
            let n_str = n.to_string();
            format!("{text} · {}", t.t("asks", &[&n_str]))
        } else {
            text
        }
    });
    let steps_list = b.push(WidgetNode {
        id: Some("steps".to_owned()),
        name: None,
        tooltip: None,
        disabled: false,
        grow: false,
        kind: WidgetKind::List(ListWidget {
            rows,
            selected: step.map(|_| at.to_string()),
            height: None,
        }),
    });
    let step_actions = {
        let up = b.icon_button(
            "move_up",
            "move-up",
            t.t("move_up", &[]),
            step.is_none() || at == 1,
        );
        let down = b.icon_button(
            "move_down",
            "move-down",
            t.t("move_down", &[]),
            step.is_none() || at == draft.steps.len(),
        );
        let rem = b.icon_button(
            "remove_step",
            "delete",
            t.t("remove_step", &[]),
            step.is_none(),
        );
        b.row(vec![up, down, rem])
    };

    let mut children = vec![name_field, steps_list, step_actions];

    if let Some(step) = step {
        let select_dd = b.push(WidgetNode {
            id: Some("select".to_owned()),
            name: None,
            tooltip: None,
            disabled: false,
            grow: false,
            kind: WidgetKind::Dropdown(SelectWidget {
                options: select_options(t),
                value: Some(step.select().as_str().to_owned()),
                label: Some(t.t("select_after", &[])),
            }),
        });
        let mut inner = vec![select_dd];
        if let Step::Macro(m) = step {
            let show_check = b.push(WidgetNode {
                id: Some("show".to_owned()),
                name: None,
                tooltip: None,
                disabled: false,
                grow: false,
                kind: WidgetKind::Check(CheckWidget {
                    text: t.t("show_dialogs", &[]),
                    value: m.show,
                }),
            });
            inner.push(show_check);
            for (d_idx, dlg) in m.dialogs.iter().enumerate() {
                inner.push(build_dialog_group(&mut b, d_idx + 1, dlg, t));
            }
        }
        let at_str = at.to_string();
        children.push(b.group(t.t("step_title", &[&at_str, step.title()]), inner));
    }

    let mut slots = vec![OptionItem {
        value: "none".to_owned(),
        label: t.t("slot_none", &[]),
    }];
    for i in 1..=SLOTS {
        let s = i.to_string();
        slots.push(OptionItem {
            value: s.clone(),
            label: t.t("slot_option", &[&s]),
        });
    }
    let slot_dd = b.push(WidgetNode {
        id: Some("slot".to_owned()),
        name: None,
        tooltip: None,
        disabled: false,
        grow: false,
        kind: WidgetKind::Dropdown(SelectWidget {
            options: slots,
            value: Some(
                draft
                    .slot
                    .map_or_else(|| "none".to_owned(), |s| s.to_string()),
            ),
            label: Some(t.t("shortcut_slot", &[])),
        }),
    });
    children.push(slot_dd);

    let save_btn = b.button("save", t.t("save", &[]), Some("primary"), false);
    let cancel_btn = b.button("cancel", t.t("cancel", &[]), None, false);
    children.push(b.row(vec![save_btn, cancel_btn]));

    let root = b.column(children);
    b.finish(root)
}

#[cfg(test)]
pub mod test_helpers {
    use hikari_plugin_api::ui::{WidgetKind, WidgetNode, WidgetTree};
    use std::collections::HashSet;

    pub fn find<'a>(tree: &'a WidgetTree, id: &str) -> Option<&'a WidgetNode> {
        tree.nodes.iter().find(|n| n.id.as_deref() == Some(id))
    }

    pub fn assert_valid_tree(tree: &WidgetTree) {
        assert!(!tree.nodes.is_empty(), "empty widget tree");
        assert!(
            (tree.root as usize) < tree.nodes.len(),
            "root out of bounds"
        );
        let mut visited = vec![false; tree.nodes.len()];
        let mut ids = HashSet::new();
        let mut stack = vec![(tree.root as usize, 1usize)];
        while let Some((idx, depth)) = stack.pop() {
            assert!(depth <= 24, "widget tree depth {depth} exceeds 24");
            assert!(!visited[idx], "cycle or shared node at {idx}");
            visited[idx] = true;
            let node = &tree.nodes[idx];
            if let Some(id) = &node.id
                && !id.is_empty()
            {
                assert!(ids.insert(id.as_str()), "duplicate widget id {id}");
            }
            match &node.kind {
                WidgetKind::Row(ch) | WidgetKind::Column(ch) => {
                    for &c in ch {
                        assert!((c as usize) < tree.nodes.len());
                        stack.push((c as usize, depth + 1));
                    }
                }
                WidgetKind::Group(g) => {
                    for &c in &g.children {
                        assert!((c as usize) < tree.nodes.len());
                        stack.push((c as usize, depth + 1));
                    }
                }
                WidgetKind::Grid(g) => {
                    assert!(g.columns >= 1);
                    for &c in &g.children {
                        assert!((c as usize) < tree.nodes.len());
                        stack.push((c as usize, depth + 1));
                    }
                }
                WidgetKind::Choice(s) => {
                    assert!((2..=4).contains(&s.options.len()));
                }
                _ => {}
            }
        }
        assert!(visited.iter().all(|&v| v), "unreachable nodes in tree");
    }
}

#[cfg(test)]
mod tests {
    use super::test_helpers::{assert_valid_tree, find};
    use super::*;
    use crate::model::{
        Control, Field, MacroRanEvent, RanDialog, command_step, macro_step, new_chain,
    };
    use crate::replay::tests::FakeTranslator;
    use serde_json::json;

    fn macro_with_fields(name: &str, fields: Vec<Field>) -> Step {
        let mut step = macro_step(&MacroRanEvent {
            ok: true,
            file: Some("f.lua".to_owned()),
            macro_name: name.to_owned(),
            outcome: None,
            dialogs: vec![RanDialog {
                key: Some("0123456789abcdef".to_owned()),
                button: Some("Apply".to_owned()),
                values: Default::default(),
                controls: Vec::new(),
            }],
        });
        if let Step::Macro(ref mut m) = step {
            m.dialogs[0].fields = fields;
        }
        step
    }

    fn field(name: &str, kind: &str, mode: FieldMode, value: serde_json::Value) -> Field {
        Field {
            name: name.to_owned(),
            kind: Some(kind.to_owned()),
            mode,
            value,
            title: Some(name.to_owned()),
            control: Control::default(),
        }
    }

    fn loaded_set() -> HashSet<String> {
        ["Glow", "Fade"].into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn library_lists_each_chain_with_steps_asks_slot_and_missing_status() {
        let mut imported = macro_with_fields("Fade", vec![]);
        if let Step::Macro(ref mut m) = imported {
            m.learn = true;
        }
        let mut signs = new_chain("Signs");
        signs.slot = Some(1);
        signs.steps = vec![
            macro_with_fields(
                "Glow",
                vec![field("blur", "intedit", FieldMode::Ask, json!(2))],
            ),
            command_step("X", Some("Duplicate")),
        ];
        let mut fade_fix = new_chain("Fade fix");
        fade_fix.steps = vec![imported];
        let mut old = new_chain("Old");
        old.steps = vec![macro_with_fields("Gone/Away", vec![])];

        let chains = vec![signs, fade_fix, old];
        let loaded = loaded_set();
        let tree = library(
            &chains,
            &LibraryState {
                selected: Some("Signs"),
                notice: None,
            },
            &loaded,
            &FakeTranslator,
        );
        assert_valid_tree(&tree);
        let WidgetKind::List(list) = &find(&tree, "chains").unwrap().kind else {
            panic!("expected list");
        };
        assert_eq!(list.selected.as_deref(), Some("c1"));
        assert_eq!(list.rows[0].id, "c1");
        assert_eq!(list.rows[0].text, "Signs");
        assert_eq!(
            list.rows[0].detail.as_deref(),
            Some("steps(2) · asks(1) · slot(1)")
        );
        assert_eq!(list.rows[0].icon, None);
        assert_eq!(list.rows[1].detail.as_deref(), Some("steps(1) · learns"));
        assert_eq!(list.rows[2].id, "c3");
        assert_eq!(list.rows[2].text, "Old");
        assert_eq!(
            list.rows[2].detail.as_deref(),
            Some("steps(1) · not_loaded(Gone/Away)")
        );
        assert_eq!(list.rows[2].icon.as_deref(), Some("notice-warning"));

        let mut gone_learning = macro_with_fields("Gone/Away", vec![]);
        if let Step::Macro(ref mut m) = gone_learning {
            m.learn = true;
        }
        let mut old2 = new_chain("Old");
        old2.steps = vec![gone_learning];
        let tree2 = library(&[old2], &LibraryState::default(), &loaded, &FakeTranslator);
        let WidgetKind::List(list2) = &find(&tree2, "chains").unwrap().kind else {
            panic!("expected list");
        };
        assert_eq!(
            list2.rows[0].detail.as_deref(),
            Some("steps(1) · not_loaded(Gone/Away)")
        );
        assert!(!find(&tree, "run").unwrap().disabled);
    }

    #[test]
    fn empty_library_shows_empty_state_and_disables_chain_actions() {
        let loaded = loaded_set();
        let tree = library(&[], &LibraryState::default(), &loaded, &FakeTranslator);
        assert_valid_tree(&tree);
        assert!(find(&tree, "chains").is_none());
        let WidgetKind::Column(root_children) = &tree.nodes[tree.root as usize].kind else {
            panic!("expected column");
        };
        let WidgetKind::Empty(empty) = &tree.nodes[root_children[1] as usize].kind else {
            panic!("expected empty widget");
        };
        assert_eq!(empty.text, "empty");
        assert!(find(&tree, "run").unwrap().disabled);
        assert!(find(&tree, "edit").unwrap().disabled);
        assert!(find(&tree, "delete").unwrap().disabled);
        assert!(!find(&tree, "record").unwrap().disabled);
        assert!(tree.menu.is_empty());
    }

    #[test]
    fn stopped_chain_shows_where_it_stopped_and_offers_undo() {
        let mut signs = new_chain("Signs");
        signs.steps = vec![
            macro_with_fields("Glow", vec![]),
            macro_with_fields("Fade", vec![]),
            macro_with_fields("Glow", vec![]),
        ];
        let n = Notice {
            chain: "Signs".to_owned(),
            step: 3,
            message: "boom".to_owned(),
            steps: 2,
        };
        let tree = library(
            &[signs],
            &LibraryState {
                selected: Some("Signs"),
                notice: Some(&n),
            },
            &loaded_set(),
            &FakeTranslator,
        );
        assert_valid_tree(&tree);
        let WidgetKind::Label(lbl) = &find(&tree, "notice").unwrap().kind else {
            panic!("expected label");
        };
        assert_eq!(lbl.text, "stopped(Signs,3,Glow,boom) undo_hint(2)");
        assert!(matches!(
            find(&tree, "undo_chain").unwrap().kind,
            WidgetKind::Button(_)
        ));
        assert!(matches!(
            find(&tree, "show_log").unwrap().kind,
            WidgetKind::Button(_)
        ));
    }

    #[test]
    fn stop_at_first_step_has_nothing_to_undo() {
        let mut signs = new_chain("Signs");
        signs.steps = vec![macro_with_fields("Glow", vec![])];
        let n = Notice {
            chain: "Signs".to_owned(),
            step: 1,
            message: "boom".to_owned(),
            steps: 0,
        };
        let tree = library(
            &[signs],
            &LibraryState {
                selected: Some("Signs"),
                notice: Some(&n),
            },
            &loaded_set(),
            &FakeTranslator,
        );
        assert_valid_tree(&tree);
        let WidgetKind::Label(lbl) = &find(&tree, "notice").unwrap().kind else {
            panic!("expected label");
        };
        assert_eq!(lbl.text, "stopped(Signs,1,Glow,boom)");
        assert!(find(&tree, "undo_chain").is_none());
    }

    #[test]
    fn recording_shows_steps_and_name() {
        let mut upper = macro_with_fields("Upper", vec![]);
        if let Step::Macro(ref mut m) = upper {
            m.dialogs.clear();
        }
        let steps = vec![
            macro_with_fields(
                "Glow",
                vec![field("blur", "intedit", FieldMode::Constant, json!(2))],
            ),
            command_step("X", Some("Duplicate")),
            upper,
        ];
        let tree = recording("Signs", &steps, &FakeTranslator);
        assert_valid_tree(&tree);
        let WidgetKind::Text(rec_name) = &find(&tree, "rec_name").unwrap().kind else {
            panic!("expected text");
        };
        assert_eq!(rec_name.value, "Signs");
        let WidgetKind::List(rec_steps) = &find(&tree, "rec_steps").unwrap().kind else {
            panic!("expected list");
        };
        assert_eq!(rec_steps.rows.len(), 3);
        assert_eq!(rec_steps.rows[0].text, "1. Glow");
        assert_eq!(rec_steps.rows[0].detail.as_deref(), Some("dialogs(1)"));
        assert_eq!(rec_steps.rows[0].icon.as_deref(), Some("automation"));
        assert_eq!(rec_steps.rows[1].text, "2. Duplicate");
        assert_eq!(rec_steps.rows[1].detail.as_deref(), Some("command"));
        assert_eq!(rec_steps.rows[1].icon.as_deref(), Some("hotkeys"));
        assert_eq!(rec_steps.rows[2].text, "3. Upper");
        assert_eq!(rec_steps.rows[2].detail.as_deref(), Some("no_dialog"));
        assert_eq!(rec_steps.rows[2].icon.as_deref(), Some("automation"));

        let WidgetKind::Button(stop) = &find(&tree, "stop").unwrap().kind else {
            panic!("expected button");
        };
        assert_eq!(stop.style.as_deref(), Some("primary"));
        let WidgetKind::Button(discard) = &find(&tree, "discard").unwrap().kind else {
            panic!("expected button");
        };
        assert_eq!(discard.style.as_deref(), Some("danger"));
    }

    #[test]
    fn editor_shows_step_selection_dialogs_and_field_modes_beside_values() {
        let mut glow = macro_with_fields(
            "Glow",
            vec![
                field("blur", "intedit", FieldMode::Ask, json!(2)),
                field("layers", "intedit", FieldMode::Exclude, json!(3)),
                field("keep", "checkbox", FieldMode::Constant, json!(true)),
            ],
        );
        glow.set_select(SelectMode::Changed);
        let mut draft = new_chain("Signs");
        draft.slot = Some(2);
        draft.steps = vec![macro_with_fields("Fade", vec![]), glow];
        let tree = editor(&draft, 2, &FakeTranslator);
        assert_valid_tree(&tree);

        let WidgetKind::Text(name) = &find(&tree, "name").unwrap().kind else {
            panic!("expected text");
        };
        assert_eq!(name.value, "Signs");
        let WidgetKind::List(steps) = &find(&tree, "steps").unwrap().kind else {
            panic!("expected list");
        };
        assert_eq!(steps.selected.as_deref(), Some("2"));
        assert_eq!(
            steps.rows[1].detail.as_deref(),
            Some("select_changed · asks(1)")
        );
        let WidgetKind::Dropdown(sel) = &find(&tree, "select").unwrap().kind else {
            panic!("expected dropdown");
        };
        assert_eq!(sel.value.as_deref(), Some("changed"));
        let WidgetKind::Check(show) = &find(&tree, "show").unwrap().kind else {
            panic!("expected check");
        };
        assert!(!show.value);
        let WidgetKind::Choice(mode) = &find(&tree, "mode:1:1").unwrap().kind else {
            panic!("expected choice");
        };
        assert_eq!(mode.value.as_deref(), Some("ask"));
        assert_eq!(mode.options[0].value, "constant");
        assert_eq!(mode.options[0].label, "mode_constant");
        assert!(matches!(
            find(&tree, "value:1:1").unwrap().kind,
            WidgetKind::Number(_)
        ));
        assert!(find(&tree, "value:1:2").unwrap().disabled);
        assert!(matches!(
            find(&tree, "value:1:3").unwrap().kind,
            WidgetKind::Check(_)
        ));
        let WidgetKind::Dropdown(slot) = &find(&tree, "slot").unwrap().kind else {
            panic!("expected dropdown");
        };
        assert_eq!(slot.value.as_deref(), Some("2"));
        assert!(!find(&tree, "move_up").unwrap().disabled);
        assert!(find(&tree, "move_down").unwrap().disabled);
    }

    #[test]
    fn command_step_has_no_dialogs_to_edit() {
        let mut draft = new_chain("Signs");
        draft.steps = vec![command_step("X", Some("Duplicate"))];
        let tree = editor(&draft, 1, &FakeTranslator);
        assert_valid_tree(&tree);
        let WidgetKind::Dropdown(sel) = &find(&tree, "select").unwrap().kind else {
            panic!("expected dropdown");
        };
        assert_eq!(sel.value.as_deref(), Some("macro"));
        assert!(find(&tree, "show").is_none());
        assert!(find(&tree, "mode:1:1").is_none());
    }
}
