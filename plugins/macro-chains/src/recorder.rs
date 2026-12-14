use crate::model::{self, Chain, CommandRanEvent, MacroRanEvent, Step};

const SKIPPED: [&str; 2] = ["GLOBAL_UNDO", "GLOBAL_REDO"];

#[derive(Clone, Debug)]
pub struct Recorder {
    own: String,
    chain: Option<Chain>,
    undone: Vec<Step>,
}

impl Recorder {
    pub fn new(own: impl Into<String>) -> Self {
        Self {
            own: own.into(),
            chain: None,
            undone: Vec::new(),
        }
    }

    pub fn recording(&self) -> bool {
        self.chain.is_some()
    }

    pub fn start(&mut self, name: impl Into<String>) {
        self.chain = Some(model::new_chain(name));
        self.undone.clear();
    }

    pub fn stop(&mut self) -> Option<Chain> {
        self.chain.take()
    }

    fn push(&mut self, step: Step) {
        if let Some(chain) = &mut self.chain {
            chain.steps.push(step);
            self.undone.clear();
        }
    }

    pub fn macro_ran(&mut self, data: &MacroRanEvent) {
        if self.chain.is_some() && data.ok {
            self.push(model::macro_step(data));
        }
    }

    pub fn command_ran(&mut self, data: &CommandRanEvent, name: Option<&str>) {
        let Some(chain) = &mut self.chain else {
            return;
        };
        if !data.ok {
            return;
        }
        if data.command == "GLOBAL_UNDO" {
            if let Some(last) = chain.steps.pop() {
                self.undone.push(last);
            }
        } else if data.command == "GLOBAL_REDO" {
            if let Some(restored) = self.undone.pop() {
                chain.steps.push(restored);
            }
        } else if !SKIPPED.contains(&data.command.as_str())
            && !data.command.starts_with("macro:")
            && !data.command.starts_with(&self.own)
        {
            self.push(model::command_step(&data.command, name));
        }
    }

    pub fn steps(&self) -> &[Step] {
        self.chain.as_ref().map_or(&[], |c| c.steps.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Control, RanDialog, Step};
    use serde_json::json;
    use std::collections::BTreeMap;

    fn ran(macro_name: &str, ok: bool) -> MacroRanEvent {
        MacroRanEvent {
            file: Some("f.lua".to_owned()),
            macro_name: macro_name.to_owned(),
            ok,
            outcome: Some(if ok { "applied" } else { "failed" }.to_owned()),
            dialogs: vec![RanDialog {
                key: Some("0123456789abcdef".to_owned()),
                button: Some("OK".to_owned()),
                values: BTreeMap::from([("n".to_owned(), json!(1))]),
                controls: vec![Control {
                    name: "n".to_owned(),
                    kind: "intedit".to_owned(),
                    ..Control::default()
                }],
            }],
        }
    }

    #[test]
    fn only_what_ran_while_recording_becomes_a_step_in_order() {
        let mut r = Recorder::new("plugin.hikarisub.macro-chains.");
        r.macro_ran(&ran("Before", true));
        r.start("Signs");
        assert!(r.recording());
        r.macro_ran(&ran("Fade", true));
        r.command_ran(
            &CommandRanEvent {
                command: "EDIT_LINE_DUPLICATE".to_owned(),
                ok: true,
            },
            Some("Duplicate lines"),
        );
        r.macro_ran(&ran("Shift", true));
        let chain = r.stop().unwrap();
        assert!(!r.recording());
        r.macro_ran(&ran("After", true));

        assert_eq!(chain.name, "Signs");
        assert_eq!(chain.steps.len(), 3);
        let Step::Macro(ref s1) = chain.steps[0] else {
            panic!("expected macro");
        };
        let Step::Command(ref s2) = chain.steps[1] else {
            panic!("expected command");
        };
        let Step::Macro(ref s3) = chain.steps[2] else {
            panic!("expected macro");
        };
        assert_eq!(s1.macro_name, "Fade");
        assert_eq!(s2.command, "EDIT_LINE_DUPLICATE");
        assert_eq!(s2.name, "Duplicate lines");
        assert_eq!(s3.macro_name, "Shift");
    }

    #[test]
    fn failed_runs_macro_menu_and_own_commands_are_left_out() {
        let mut r = Recorder::new("plugin.hikarisub.macro-chains.");
        r.start("x");
        r.macro_ran(&ran("Broke", false));
        r.command_ran(
            &CommandRanEvent {
                command: "macro:f.lua:0".to_owned(),
                ok: true,
            },
            None,
        );
        r.command_ran(
            &CommandRanEvent {
                command: "plugin.hikarisub.macro-chains.record".to_owned(),
                ok: true,
            },
            None,
        );
        r.command_ran(
            &CommandRanEvent {
                command: "EDIT_LINE_DELETE".to_owned(),
                ok: false,
            },
            None,
        );
        assert!(r.stop().unwrap().steps.is_empty());
    }

    #[test]
    fn undo_takes_last_step_back_and_redo_returns_it() {
        let mut r = Recorder::new("plugin.hikarisub.macro-chains.");
        r.start("x");
        r.macro_ran(&ran("One", true));
        r.macro_ran(&ran("Two", true));
        r.command_ran(
            &CommandRanEvent {
                command: "GLOBAL_UNDO".to_owned(),
                ok: true,
            },
            None,
        );
        assert_eq!(r.steps().len(), 1);
        r.command_ran(
            &CommandRanEvent {
                command: "GLOBAL_REDO".to_owned(),
                ok: true,
            },
            None,
        );
        assert_eq!(r.steps()[1].title(), "Two");
        r.command_ran(
            &CommandRanEvent {
                command: "GLOBAL_UNDO".to_owned(),
                ok: true,
            },
            None,
        );
        r.macro_ran(&ran("Three", true));
        r.command_ran(
            &CommandRanEvent {
                command: "GLOBAL_REDO".to_owned(),
                ok: true,
            },
            None,
        );
        let steps = r.stop().unwrap().steps;
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1].title(), "Three");
    }
}
