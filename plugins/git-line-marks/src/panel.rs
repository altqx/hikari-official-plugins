use std::collections::HashMap;

use hikari_plugin_api::ui::{
    ButtonWidget, CanvasWidget, CheckWidget, DrawOp, EmptyWidget, GroupWidget, IconButtonWidget,
    LabelWidget, ListRow, ListWidget, ProgressWidget, RectOp, TextOp, TextWidget, TreeRow,
    TreeWidget, WidgetKind, WidgetNode, WidgetTree,
};

use crate::compare::{CompareDone, VcsRefs};
use crate::diff::DiffResult;

pub const ID: &str = "marks";

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemInfo {
    pub state: &'static str,
    pub message: Option<String>,
    pub folder: Option<String>,
    pub command: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct PanelState {
    pub title: Option<String>,
    pub refs: Option<VcsRefs>,
    pub search: String,
    pub picked: Option<String>,
    pub ref_name: Option<String>,
    pub compared: Option<String>,
    pub on_save: bool,
    pub busy: bool,
    pub problem: Option<ProblemInfo>,
    pub done: Option<CompareDone>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefItem {
    pub id: String,
    pub text: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefGroup {
    pub id: String,
    pub title: String,
    pub children: Vec<RefItem>,
    pub expanded: bool,
}

pub fn civil(seconds: i64) -> (i64, u32, u32) {
    let z = seconds.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

pub fn date(seconds: i64, newest: Option<i64>) -> String {
    let (year, month, day) = civil(seconds);
    let (this_year, _, _) = civil(newest.unwrap_or(seconds));
    let month_name = MONTHS[(month.saturating_sub(1) as usize).min(11)];
    if year == this_year {
        format!("{day} {month_name}")
    } else {
        format!("{day} {month_name} {year}")
    }
}

pub fn short(commit: &str) -> &str {
    let mut end = commit.len().min(7);
    while end > 0 && !commit.is_char_boundary(end) {
        end -= 1;
    }
    &commit[..end]
}

fn matches_search(search_lower: &str, fields: &[&str]) -> bool {
    if search_lower.is_empty() {
        return true;
    }
    fields
        .iter()
        .any(|text| text.to_lowercase().contains(search_lower))
}

pub fn refs_tree<F>(
    refs: &VcsRefs,
    search: &str,
    picked: Option<&str>,
    mut t: F,
) -> (Vec<RefGroup>, Option<String>)
where
    F: FnMut(&str, &[String]) -> String,
{
    let search_lower = search.to_lowercase();
    let newest = refs.commits.iter().map(|c| c.time).max().unwrap_or(0);
    let times: HashMap<&str, i64> = refs
        .commits
        .iter()
        .map(|c| (c.commit.as_str(), c.time))
        .collect();
    let when = |commit: &str| -> String {
        times
            .get(commit)
            .map(|&secs| format!(" · {}", date(secs, Some(newest))))
            .unwrap_or_default()
    };

    let mut ordered = Vec::with_capacity(refs.branches.len());
    for b in &refs.branches {
        if b.current {
            ordered.insert(0, b);
        } else {
            ordered.push(b);
        }
    }

    let mut branches = Vec::new();
    for b in ordered {
        let s = short(&b.commit);
        if matches_search(&search_lower, &[&b.name, s]) {
            let prefix = if b.current {
                format!("{} · ", t("picker.current", &[]))
            } else {
                String::new()
            };
            branches.push(RefItem {
                id: format!("ref:{}", b.name),
                text: b.name.clone(),
                detail: format!("{prefix}{s}{}", when(&b.commit)),
            });
        }
    }

    let mut tags = Vec::new();
    for tag in &refs.tags {
        let s = short(&tag.commit);
        if matches_search(&search_lower, &[&tag.name, s]) {
            tags.push(RefItem {
                id: format!("ref:{}", tag.name),
                text: tag.name.clone(),
                detail: format!("{s}{}", when(&tag.commit)),
            });
        }
    }

    let mut commits = Vec::new();
    for c in &refs.commits {
        if matches_search(&search_lower, &[&c.summary, &c.commit, &c.author]) {
            commits.push(RefItem {
                id: format!("ref:{}", c.commit),
                text: c.summary.clone(),
                detail: format!(
                    "{} · {} · {}",
                    short(&c.commit),
                    c.author,
                    date(c.time, Some(newest))
                ),
            });
        }
    }

    let mut rows = Vec::new();
    if !branches.is_empty() {
        rows.push(RefGroup {
            id: "group:branches".to_owned(),
            title: t("picker.branches", &[]),
            children: branches,
            expanded: true,
        });
    }
    if !tags.is_empty() {
        rows.push(RefGroup {
            id: "group:tags".to_owned(),
            title: t("picker.tags", &[]),
            children: tags,
            expanded: true,
        });
    }
    if !commits.is_empty() {
        rows.push(RefGroup {
            id: "group:commits".to_owned(),
            title: t("picker.commits", &[refs.commits.len().to_string()]),
            children: commits,
            expanded: !search_lower.is_empty(),
        });
    }

    let selected = picked.map(|p| format!("ref:{p}"));
    (rows, selected)
}

fn picker_stays(state: &str) -> bool {
    matches!(
        state,
        "no_file" | "no_ref" | "not_ass_at_ref" | "failed" | "timed_out" | "too_large" | "not_text"
    )
}

struct TreeBuilder {
    nodes: Vec<WidgetNode>,
}

impl TreeBuilder {
    fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    fn push(&mut self, node: WidgetNode) -> u32 {
        let idx = self.nodes.len() as u32;
        self.nodes.push(node);
        idx
    }

    fn finish(self, root: u32) -> WidgetTree {
        WidgetTree {
            nodes: self.nodes,
            root,
            menu: Vec::new(),
            drop: false,
        }
    }
}

fn node(id: Option<&str>, kind: WidgetKind) -> WidgetNode {
    WidgetNode {
        id: id.map(str::to_owned),
        name: None,
        tooltip: None,
        disabled: false,
        grow: false,
        kind,
    }
}

fn build_legend<F>(builder: &mut TreeBuilder, result: &DiffResult, t: &mut F) -> u32
where
    F: FnMut(&str, &[String]) -> String,
{
    let items = [
        ("success", t("summary.added", &[result.added.to_string()])),
        (
            "warning",
            t("summary.changed", &[result.changed.to_string()]),
        ),
        (
            "danger",
            t("summary.removed", &[result.removed.to_string()]),
        ),
    ];
    let mut draw = Vec::with_capacity(items.len() * 2);
    let mut x = 0.0;
    let mut spoken = Vec::with_capacity(items.len());
    for (colour, text) in &items {
        draw.push(DrawOp::Rect(RectOp {
            x,
            y: 3.0,
            w: 4.0,
            h: 14.0,
            fill: Some((*colour).to_owned()),
            stroke: None,
            width: None,
            radius: None,
        }));
        draw.push(DrawOp::Text(TextOp {
            x: x + 10.0,
            y: 15.0,
            text: text.clone(),
            fill: Some("text".to_owned()),
            align: None,
            size: None,
        }));
        x += 18.0 + 7.0 * (text.len() as f64);
        spoken.push(text.clone());
    }

    builder.push(node(
        Some("legend"),
        WidgetKind::Canvas(CanvasWidget {
            height: 20,
            width: None,
            draw,
            name: t("summary.name", &[]),
            description: Some(spoken.join(", ")),
            hover: false,
        }),
    ))
}

fn build_problem<F>(
    builder: &mut TreeBuilder,
    state: &PanelState,
    p: &ProblemInfo,
    t: &mut F,
) -> u32
where
    F: FnMut(&str, &[String]) -> String,
{
    let s = p.state;
    let name = state.title.as_deref().unwrap_or("");
    let ref_str = state
        .ref_name
        .as_deref()
        .or(state.picked.as_deref())
        .unwrap_or("");
    let folder = p.folder.as_deref().unwrap_or("");
    let message = p.message.as_deref().unwrap_or("");

    let mut children = Vec::new();
    children.push(builder.push(node(
        None,
        WidgetKind::Label(LabelWidget {
            text: t(
                &format!("problem.{s}.title"),
                &[name.to_owned(), ref_str.to_owned()],
            ),
            style: Some("heading".to_owned()),
            wrap: false,
        }),
    )));
    children.push(builder.push(node(
        None,
        WidgetKind::Label(LabelWidget {
            text: t(
                &format!("problem.{s}.body"),
                &[
                    name.to_owned(),
                    ref_str.to_owned(),
                    folder.to_owned(),
                    message.to_owned(),
                ],
            ),
            style: Some("muted".to_owned()),
            wrap: true,
        }),
    )));

    if s == "unsafe_repository" {
        children.push(builder.push(node(
            Some("safe-command"),
            WidgetKind::Text(TextWidget {
                value: p.command.clone().unwrap_or_default(),
                placeholder: None,
                label: Some(t("problem.unsafe_repository.command", &[])),
                multiline_rows: Some(2),
            }),
        )));
    }
    if s == "no_path" {
        children.push(builder.push(node(
            Some("save"),
            WidgetKind::Button(ButtonWidget {
                text: t("action.save", &[]),
                style: None,
                icon: Some("save".to_owned()),
            }),
        )));
    } else if !matches!(s, "no_file" | "no_ref" | "not_ass_at_ref" | "not_ass") {
        children.push(builder.push(node(
            Some("reload"),
            WidgetKind::Button(ButtonWidget {
                text: t("action.refresh", &[]),
                style: None,
                icon: Some("refresh".to_owned()),
            }),
        )));
    }

    builder.push(node(None, WidgetKind::Column(children)))
}

fn flatten_ref_groups(groups: &[RefGroup]) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    for group in groups {
        let parent_idx = rows.len() as u32;
        rows.push(TreeRow {
            id: group.id.clone(),
            text: group.title.clone(),
            parent: None,
            expanded: group.expanded,
            icon: None,
        });
        for item in &group.children {
            let text = if item.detail.is_empty() {
                item.text.clone()
            } else {
                format!("{} · {}", item.text, item.detail)
            };
            rows.push(TreeRow {
                id: item.id.clone(),
                text,
                parent: Some(parent_idx),
                expanded: false,
                icon: None,
            });
        }
    }
    rows
}

pub fn build_tree<F>(state: &PanelState, mut t: F) -> WidgetTree
where
    F: FnMut(&str, &[String]) -> String,
{
    let mut builder = TreeBuilder::new();
    let mut children = Vec::new();

    children.push(builder.push(node(
        None,
        WidgetKind::Label(LabelWidget {
            text: t(
                "panel.compare_with",
                &[state.title.clone().unwrap_or_default()],
            ),
            style: Some("muted".to_owned()),
            wrap: false,
        }),
    )));

    let show_picker = state.refs.is_some()
        && !state
            .problem
            .as_ref()
            .is_some_and(|p| !picker_stays(p.state));

    if show_picker && let Some(refs) = &state.refs {
        let (groups, selected) = refs_tree(refs, &state.search, state.picked.as_deref(), &mut t);
        let search_label = t("picker.search", &[]);
        let mut search_node = node(
            Some("search"),
            WidgetKind::Text(TextWidget {
                value: state.search.clone(),
                placeholder: Some(search_label.clone()),
                label: None,
                multiline_rows: None,
            }),
        );
        search_node.name = Some(search_label);
        children.push(builder.push(search_node));

        if groups.is_empty() && !state.search.is_empty() {
            children.push(builder.push(node(
                None,
                WidgetKind::Empty(EmptyWidget {
                    text: t("picker.typed", std::slice::from_ref(&state.search)),
                }),
            )));
        } else {
            let mut tree_node = node(
                Some("refs"),
                WidgetKind::Tree(TreeWidget {
                    rows: flatten_ref_groups(&groups),
                    selected,
                    height: Some(200),
                }),
            );
            tree_node.name = Some(t("picker.name", &[]));
            children.push(builder.push(tree_node));
        }

        let mut compare_btn = node(
            Some("compare"),
            WidgetKind::Button(ButtonWidget {
                text: t("action.compare", &[]),
                style: Some("primary".to_owned()),
                icon: None,
            }),
        );
        compare_btn.disabled = state.picked.is_none() || state.busy;
        let compare_idx = builder.push(compare_btn);

        let mut spacer = node(
            None,
            WidgetKind::Label(LabelWidget {
                text: String::new(),
                style: None,
                wrap: false,
            }),
        );
        spacer.grow = true;
        let spacer_idx = builder.push(spacer);

        let refresh_idx = builder.push(node(
            Some("refresh"),
            WidgetKind::IconButton(IconButtonWidget {
                icon: "refresh".to_owned(),
                name: t("action.refresh", &[]),
                checked: false,
            }),
        ));
        let clear_idx = builder.push(node(
            Some("clear"),
            WidgetKind::IconButton(IconButtonWidget {
                icon: "clear".to_owned(),
                name: t("action.clear", &[]),
                checked: false,
            }),
        ));
        children.push(builder.push(node(
            None,
            WidgetKind::Row(vec![compare_idx, spacer_idx, refresh_idx, clear_idx]),
        )));

        children.push(builder.push(node(
            Some("on-save"),
            WidgetKind::Check(CheckWidget {
                text: t("action.on_save", &[]),
                value: state.on_save,
            }),
        )));
    }

    if state.busy {
        children.push(builder.push(node(
            None,
            WidgetKind::Progress(ProgressWidget {
                value: None,
                text: Some(t(
                    "panel.comparing",
                    &[state.picked.clone().unwrap_or_default()],
                )),
            }),
        )));
    } else if let Some(problem) = &state.problem {
        let problem_idx = build_problem(&mut builder, state, problem, &mut t);
        children.push(problem_idx);
    } else if let Some(done) = &state.done {
        let compared = state.compared.as_deref().unwrap_or("");
        let legend_idx = build_legend(&mut builder, &done.result, &mut t);
        let detail_idx = builder.push(node(
            None,
            WidgetKind::Label(LabelWidget {
                text: t(
                    "summary.detail",
                    &[
                        short(&done.commit).to_owned(),
                        done.entries.len().to_string(),
                    ],
                ),
                style: Some("small".to_owned()),
                wrap: false,
            }),
        ));
        children.push(builder.push(node(
            None,
            WidgetKind::Group(GroupWidget {
                title: t("summary.title", &[compared.to_owned()]),
                children: vec![legend_idx, detail_idx],
            }),
        )));

        if done.found > done.marks.len() {
            children.push(builder.push(node(
                None,
                WidgetKind::Label(LabelWidget {
                    text: t(
                        "summary.capped",
                        &[done.marks.len().to_string(), done.found.to_string()],
                    ),
                    style: Some("small".to_owned()),
                    wrap: true,
                }),
            )));
        }

        if !done.entries.is_empty() {
            let rows = done
                .entries
                .iter()
                .map(|entry| ListRow {
                    id: entry.line.to_string(),
                    text: t("list.line", &[entry.row.to_string()]),
                    detail: Some(entry.text.clone()),
                    icon: None,
                })
                .collect();
            let mut list_node = node(
                Some("changes"),
                WidgetKind::List(ListWidget {
                    rows,
                    selected: None,
                    height: None,
                }),
            );
            list_node.grow = true;
            list_node.name = Some(t("list.name", &[]));
            children.push(builder.push(list_node));
        } else {
            children.push(builder.push(node(
                None,
                WidgetKind::Empty(EmptyWidget {
                    text: t("summary.none", &[compared.to_owned()]),
                }),
            )));
        }
    } else if state.refs.is_some() {
        children.push(builder.push(node(
            None,
            WidgetKind::Empty(EmptyWidget {
                text: t("panel.pick", &[]),
            }),
        )));
    }

    let root = builder.push(node(None, WidgetKind::Column(children)));
    builder.finish(root)
}
