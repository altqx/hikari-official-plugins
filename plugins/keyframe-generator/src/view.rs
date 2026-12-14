use hikari_plugin_api::ui::{
    ButtonWidget, EmptyWidget, GroupWidget, LabelWidget, NumberWidget, SliderWidget, WidgetKind,
    WidgetNode, WidgetTree,
};

use crate::scan::{FoundResult, ScanOptions, format_count};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub style: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    pub saved: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelState {
    pub video: bool,
    pub busy: bool,
    pub result: Option<FoundResult>,
    pub applied: Option<Applied>,
    pub note: Option<Note>,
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

    fn plain(&mut self, kind: WidgetKind) -> u32 {
        self.push(WidgetNode {
            id: None,
            name: None,
            tooltip: None,
            disabled: false,
            grow: false,
            kind,
        })
    }

    fn label(
        &mut self,
        text: impl Into<String>,
        style: Option<&str>,
        wrap: bool,
        grow: bool,
    ) -> u32 {
        self.push(WidgetNode {
            id: None,
            name: None,
            tooltip: None,
            disabled: false,
            grow,
            kind: WidgetKind::Label(LabelWidget {
                text: text.into(),
                style: style.map(str::to_owned),
                wrap,
            }),
        })
    }

    fn button(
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

    fn finish(self, root: u32) -> WidgetTree {
        WidgetTree {
            nodes: self.nodes,
            root,
            menu: Vec::new(),
            drop: false,
        }
    }
}

fn push_controls(b: &mut TreeBuilder, settings: ScanOptions, off: bool) -> Vec<u32> {
    let slider = b.push(WidgetNode {
        id: Some("sensitivity".to_owned()),
        name: None,
        tooltip: Some("Higher finds more cuts, lower only the clearest.".to_owned()),
        disabled: off,
        grow: false,
        kind: WidgetKind::Slider(SliderWidget {
            value: f64::from(settings.sensitivity),
            minimum: Some(0.0),
            maximum: Some(100.0),
            step: Some(1.0),
            label: Some("Sensitivity".to_owned()),
        }),
    });

    let fewer = b.label("Fewer cuts", Some("small"), false, true);
    let more = b.label("More cuts", Some("small"), false, false);
    let hint_row = b.plain(WidgetKind::Row(vec![fewer, more]));

    let min_gap = b.push(WidgetNode {
        id: Some("min-gap".to_owned()),
        name: None,
        tooltip: None,
        disabled: off,
        grow: false,
        kind: WidgetKind::Number(NumberWidget {
            value: settings.min_gap as f64,
            minimum: Some(1.0),
            maximum: Some(1000.0),
            step: Some(1.0),
            decimals: None,
            unit: Some("frames".to_owned()),
            label: Some("Minimum gap".to_owned()),
        }),
    });

    vec![slider, hint_row, min_gap]
}

fn shot_length(result: &FoundResult) -> Option<String> {
    let count = result.keyframes.len();
    if count == 0 {
        return None;
    }
    if let Some(dur) = result.duration {
        return Some(format!(
            "a shot every {:.1} s on average",
            dur / count as f64 / 1000.0
        ));
    }
    let avg_frames = ((result.frames as f64) / (count as f64) + 0.5).floor() as usize;
    Some(format!("a shot every {avg_frames} frames on average"))
}

fn push_summary(b: &mut TreeBuilder, result: &FoundResult, applied: Option<&Applied>) -> u32 {
    let count = result.keyframes.len();
    let title = if count == 1 {
        "Found 1 keyframe".to_owned()
    } else {
        format!("Found {} keyframes", format_count(count))
    };

    let mut children = Vec::new();
    if let Some(applied) = applied {
        let text = match &applied.saved {
            Some(saved) => format!("The video’s keyframes now. Saved as {saved}."),
            None => "The video’s keyframes now.".to_owned(),
        };
        children.push(b.label(text, None, true, false));
    } else {
        let detail = format!("In {} frames", format_count(result.frames));
        let line = match shot_length(result) {
            Some(shots) => format!("{detail}: {shots}."),
            None => format!("{detail}."),
        };
        children.push(b.label(line, Some("muted"), true, false));
        let unit = if result.min_gap == 1 {
            "frame"
        } else {
            "frames"
        };
        children.push(b.label(
            format!(
                "Sensitivity {} · minimum gap {} {unit}",
                result.sensitivity, result.min_gap
            ),
            Some("small"),
            true,
            false,
        ));
    }

    let set_btn = b.button("set", "Set keyframes", Some("primary"), applied.is_some());
    let save_btn = b.button("save", "Save as keyframes file…", None, false);
    children.push(b.plain(WidgetKind::Row(vec![set_btn, save_btn])));

    b.plain(WidgetKind::Group(GroupWidget { title, children }))
}

pub fn tree(state: &PanelState, settings: ScanOptions) -> WidgetTree {
    let mut b = TreeBuilder::new();
    let mut children = Vec::new();

    if !state.video {
        children.push(b.plain(WidgetKind::Empty(EmptyWidget {
            text: "Open a video to find its keyframes.".to_owned(),
        })));
    }

    let off = state.busy || !state.video;
    children.extend(push_controls(&mut b, settings, off));

    let again = state.result.is_some() && !state.busy;
    let find_btn = b.button(
        "find",
        if again {
            "Find keyframes again"
        } else {
            "Find keyframes"
        },
        Some(if again { "normal" } else { "primary" }),
        off,
    );
    children.push(b.plain(WidgetKind::Row(vec![find_btn])));

    if state.busy {
        children.push(b.label(
            "Finding keyframes… Cancel it in the card above the status bar.",
            Some("muted"),
            true,
            false,
        ));
    } else if state.result.is_none() && state.video && state.note.is_none() {
        children.push(b.label(
            "Reads every frame of the open video. Keyframes you have now stay until you set the new ones.",
            Some("small"),
            true,
            false,
        ));
    }

    if let Some(note) = &state.note {
        children.push(b.label(
            note.text.clone(),
            Some(note.style.as_deref().unwrap_or("body")),
            true,
            false,
        ));
    }

    if let Some(result) = &state.result
        && !state.busy
    {
        children.push(push_summary(&mut b, result, state.applied.as_ref()));
    }

    let root = b.plain(WidgetKind::Column(children));
    b.finish(root)
}
