pub mod check;

use std::collections::{HashMap, HashSet};

use hikari_plugin_api::{Value, json};

const MOST: usize = 20_000;
const PAGE: usize = 5_000;

pub trait Host {
    fn call(&mut self, operation: &str, params: Value) -> Result<Value, String>;
    fn get_setting(&self, id: &str) -> Option<Value>;
    fn subscribe(&mut self, event: &str) -> Result<(), String>;
    fn t(&self, key: &str, args: &[&str]) -> String;
}

#[derive(Default)]
pub struct GlossaryPlugin {
    checked: HashMap<u64, u64>,
}

impl GlossaryPlugin {
    pub fn init(&mut self, host: &mut dyn Host) -> Result<Vec<String>, String> {
        host.subscribe("document.changed")?;
        host.subscribe("documents.changed")?;
        host.subscribe("plugin_settings.changed")?;
        self.check_all(host);
        Ok(vec!["check".to_owned()])
    }

    pub fn run_command(&mut self, host: &mut dyn Host, id: &str) -> Result<Value, String> {
        match id {
            "check" => {
                self.check_all(host);
                Ok(Value::Null)
            }
            _ => Err(format!("unknown command: {id}")),
        }
    }

    pub fn on_event(&mut self, host: &mut dyn Host, name: &str, data: &Value) {
        match name {
            "document.changed" => {
                if let Some(doc) = data.get("document").and_then(Value::as_u64) {
                    self.check_document(host, doc);
                }
            }
            "documents.changed" => {
                let mut open = HashSet::new();
                if let Some(docs) = data.get("documents").and_then(Value::as_array) {
                    for id in docs.iter().filter_map(Value::as_u64) {
                        open.insert(id);
                        if !self.checked.contains_key(&id) {
                            self.check_document(host, id);
                        }
                    }
                }
                self.checked.retain(|id, _| open.contains(id));
            }
            "plugin_settings.changed" => {
                self.check_all(host);
            }
            _ => {}
        }
    }

    fn settings(&self, host: &dyn Host) -> (Vec<check::Rule>, bool, String) {
        let terms = host
            .get_setting("terms")
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let match_case = host
            .get_setting("match-case")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let severity = match host
            .get_setting("severity")
            .and_then(|v| v.as_str().map(str::to_owned))
        {
            Some(s) if matches!(s.as_str(), "error" | "warning" | "info" | "hint") => s,
            _ => "warning".to_owned(),
        };
        (check::rules(&terms), match_case, severity)
    }

    fn read_lines(&self, host: &mut dyn Host, document: u64) -> Option<(Vec<check::Line>, u64)> {
        let mut lines = Vec::new();
        let mut offset = 0usize;
        let mut revision: Option<u64> = None;
        loop {
            let page = host
                .call(
                    "lines.list",
                    json!({
                        "document": document,
                        "offset": offset,
                        "limit": PAGE,
                        "fields": ["text", "comment"]
                    }),
                )
                .ok()?;
            let page_rev = page.get("revision").and_then(Value::as_u64)?;
            if let Some(prev) = revision
                && prev != page_rev
            {
                return None;
            }
            revision = Some(page_rev);
            let batch = page.get("lines").and_then(Value::as_array)?;
            for item in batch {
                let Some(id) = item.get("id").and_then(Value::as_u64) else {
                    continue;
                };
                let Some(text) = item.get("text").and_then(Value::as_str) else {
                    continue;
                };
                let comment = item
                    .get("comment")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                lines.push(check::Line {
                    id,
                    text: text.to_owned(),
                    comment,
                });
            }
            if batch.len() < PAGE {
                return Some((lines, revision?));
            }
            offset += PAGE;
        }
    }

    fn check_document(&mut self, host: &mut dyn Host, document: u64) {
        let (rules, match_case, severity) = self.settings(host);
        if rules.is_empty() {
            let _ = host.call("problems.clear", json!({ "document": document }));
            self.checked.remove(&document);
            return;
        }
        let Some((lines, revision)) = self.read_lines(host, document) else {
            return;
        };
        if self.checked.get(&document) == Some(&revision) {
            return;
        }
        let t = |key: &str, args: &[&str]| host.t(key, args);
        let found = check::problems(&lines, &rules, match_case, &severity, &t, MOST);
        let ok = host
            .call(
                "problems.set",
                json!({
                    "document": document,
                    "revision": revision,
                    "problems": found
                }),
            )
            .is_ok();
        if ok {
            self.checked.insert(document, revision);
        } else {
            self.checked.remove(&document);
        }
    }

    fn check_all(&mut self, host: &mut dyn Host) {
        self.checked.clear();
        let Ok(listed) = host.call("documents.list", json!({})) else {
            return;
        };
        if let Some(docs) = listed.get("documents").and_then(Value::as_array) {
            for item in docs {
                if let Some(doc) = item.get("document").and_then(Value::as_u64) {
                    self.check_document(host, doc);
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::sync::{Mutex, OnceLock};

    use super::{GlossaryPlugin, Host};
    use hikari_plugin_api::{HikariPlugin, InitContext, Value, call, events, i18n, settings};

    fn state() -> &'static Mutex<GlossaryPlugin> {
        static STATE: OnceLock<Mutex<GlossaryPlugin>> = OnceLock::new();
        STATE.get_or_init(|| Mutex::new(GlossaryPlugin::default()))
    }

    struct WasmHost;

    impl Host for WasmHost {
        fn call(&mut self, operation: &str, params: Value) -> Result<Value, String> {
            call(operation, params).map_err(|e| e.message)
        }

        fn get_setting(&self, id: &str) -> Option<Value> {
            settings::get(id).and_then(|raw| serde_json::from_str(&raw).ok())
        }

        fn subscribe(&mut self, event: &str) -> Result<(), String> {
            events::subscribe(event)
        }

        fn t(&self, key: &str, args: &[&str]) -> String {
            let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
            i18n::t(key, &owned)
        }
    }

    struct GlossaryWasm;

    impl HikariPlugin for GlossaryWasm {
        fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
            let mut plugin = state().lock().unwrap();
            plugin.init(&mut WasmHost)
        }

        fn run_command(id: &str, _args: Value, _context: Value) -> Result<Value, String> {
            let mut plugin = state().lock().unwrap();
            plugin.run_command(&mut WasmHost, id)
        }

        fn on_event(name: &str, data: Value) -> Result<(), String> {
            let mut plugin = state().lock().unwrap();
            plugin.on_event(&mut WasmHost, name, &data);
            Ok(())
        }
    }

    hikari_plugin_api::export_plugin!(GlossaryWasm);
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{GlossaryPlugin, Host, check};
    use hikari_plugin_api::{Value, json};

    fn catalog() -> HashMap<String, String> {
        serde_json::from_str(include_str!("../i18n/en.json")).expect("valid en.json")
    }

    fn format_i18n(strings: &HashMap<String, String>, key: &str, args: &[&str]) -> String {
        let template = strings.get(key).map(String::as_str).unwrap_or(key);
        let mut out = String::with_capacity(template.len());
        let mut chars = template.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '%'
                && let Some(&d) = chars.peek()
                && d.is_ascii_digit()
            {
                chars.next();
                let idx = (d as u8 - b'0') as usize;
                if idx > 0
                    && let Some(arg) = args.get(idx - 1)
                {
                    out.push_str(arg);
                    continue;
                }
            }
            out.push(c);
        }
        out
    }

    fn str_rows(rows: &[&str]) -> Vec<Value> {
        rows.iter().map(|s| json!(s)).collect()
    }

    fn hits(
        text: &str,
        rows: &[&str],
        match_case: bool,
    ) -> Vec<(usize, usize, String, Option<String>)> {
        check::find(text, &check::rules(&str_rows(rows)), match_case)
            .into_iter()
            .map(|h| (h.from, h.to, h.avoid, h.prefer))
            .collect()
    }

    #[test]
    fn rules_read_both_arrows_trim_and_keep_bare_term() {
        let rows = vec![
            json!("e-mail → email"),
            json!("  web site->website "),
            json!("utilize"),
            json!(""),
            json!("→ x"),
            json!(7),
        ];
        assert_eq!(
            check::rules(&rows),
            vec![
                check::Rule {
                    avoid: "web site".to_owned(),
                    prefer: Some("website".to_owned()),
                },
                check::Rule {
                    avoid: "utilize".to_owned(),
                    prefer: None,
                },
                check::Rule {
                    avoid: "e-mail".to_owned(),
                    prefer: Some("email".to_owned()),
                },
            ]
        );
    }

    #[test]
    fn whole_word_matches_part_of_one_does_not() {
        assert_eq!(
            hits(
                "Email the e-mail. Re-e-mails no.",
                &["e-mail -> email"],
                false
            ),
            vec![(10, 16, "e-mail".to_owned(), Some("email".to_owned()))]
        );
        assert_eq!(
            hits("okay ok OK", &["ok → fine"], false),
            vec![
                (5, 7, "ok".to_owned(), Some("fine".to_owned())),
                (8, 10, "OK".to_owned(), Some("FINE".to_owned())),
            ]
        );
    }

    #[test]
    fn case_follows_replaced_text_unless_match_case_is_on() {
        assert_eq!(
            hits("Colour colour", &["colour → color"], false),
            vec![
                (0, 6, "Colour".to_owned(), Some("Color".to_owned())),
                (7, 13, "colour".to_owned(), Some("color".to_owned())),
            ]
        );
        assert_eq!(
            hits("Colour colour", &["colour → color"], true),
            vec![(7, 13, "colour".to_owned(), Some("color".to_owned()))]
        );
    }

    #[test]
    fn override_blocks_and_escapes_never_match_and_break_words() {
        assert_eq!(
            hits("{\\i1}ok{\\i0}\\Nok\\hok {ok}", &["ok → fine"], false),
            vec![
                (5, 7, "ok".to_owned(), Some("fine".to_owned())),
                (14, 16, "ok".to_owned(), Some("fine".to_owned())),
                (18, 20, "ok".to_owned(), Some("fine".to_owned())),
            ]
        );
    }

    #[test]
    fn offsets_count_utf16_units() {
        assert_eq!(
            hits("é 😀 ok", &["ok → fine"], false),
            vec![(5, 7, "ok".to_owned(), Some("fine".to_owned()))]
        );
        assert_eq!(
            hits("caféok café ok", &["ok"], false),
            vec![(12, 14, "ok".to_owned(), None)]
        );
    }

    #[test]
    fn longer_term_wins_where_two_overlap() {
        assert_eq!(
            hits(
                "web site and site",
                &["site → page", "web site → website"],
                false
            ),
            vec![
                (0, 8, "web site".to_owned(), Some("website".to_owned())),
                (13, 17, "site".to_owned(), Some("page".to_owned())),
            ]
        );
    }

    #[test]
    fn problems_skip_comments_and_carry_fix_only_with_preferred_term() {
        let strings = catalog();
        let t = |key: &str, args: &[&str]| format_i18n(&strings, key, args);
        let lines = vec![
            check::Line {
                id: 1,
                text: "Send an e-mail.".to_owned(),
                comment: false,
            },
            check::Line {
                id: 2,
                text: "e-mail".to_owned(),
                comment: true,
            },
            check::Line {
                id: 3,
                text: "Utilize it.".to_owned(),
                comment: false,
            },
        ];
        let rules = check::rules(&str_rows(&["e-mail → email", "utilize"]));
        assert_eq!(
            check::problems(&lines, &rules, false, "warning", &t, 100),
            vec![
                check::Problem {
                    line: 1,
                    from: 8,
                    to: 14,
                    severity: "warning".to_owned(),
                    code: "glossary".to_owned(),
                    message: "Use “email”, not “e-mail”.".to_owned(),
                    fixes: Some(vec![check::QuickFix {
                        title: "Change to “email”".to_owned(),
                        edits: vec![check::TextEdit {
                            from: 8,
                            to: 14,
                            insert: "email".to_owned(),
                        }],
                    }]),
                },
                check::Problem {
                    line: 3,
                    from: 0,
                    to: 7,
                    severity: "warning".to_owned(),
                    code: "glossary".to_owned(),
                    message: "“Utilize” is on the glossary's avoid list.".to_owned(),
                    fixes: None,
                },
            ]
        );
    }

    #[test]
    fn problems_stop_at_cap() {
        let strings = catalog();
        let t = |key: &str, args: &[&str]| format_i18n(&strings, key, args);
        let lines: Vec<check::Line> = (1..=10)
            .map(|id| check::Line {
                id,
                text: "ok ok ok".to_owned(),
                comment: false,
            })
            .collect();
        let rules = check::rules(&str_rows(&["ok"]));
        assert_eq!(
            check::problems(&lines, &rules, false, "hint", &t, 25).len(),
            25
        );
    }

    struct MockHost {
        strings: HashMap<String, String>,
        settings: HashMap<String, Value>,
        documents: Vec<u64>,
        revisions: HashMap<u64, u64>,
        lines: HashMap<u64, Vec<Value>>,
        subscriptions: Vec<String>,
        calls: Vec<(String, Value)>,
    }

    impl Host for MockHost {
        fn call(&mut self, operation: &str, params: Value) -> Result<Value, String> {
            self.calls.push((operation.to_owned(), params.clone()));
            match operation {
                "documents.list" => Ok(json!({
                    "documents": self.documents.iter().map(|&d| json!({"document": d})).collect::<Vec<_>>()
                })),
                "lines.list" => {
                    let doc = params["document"].as_u64().unwrap();
                    let offset = params["offset"].as_u64().unwrap_or(0) as usize;
                    let limit = params["limit"].as_u64().unwrap_or(5000) as usize;
                    let all = self.lines.get(&doc).cloned().unwrap_or_default();
                    let end = (offset + limit).min(all.len());
                    let slice = if offset < all.len() {
                        all[offset..end].to_vec()
                    } else {
                        Vec::new()
                    };
                    Ok(json!({
                        "revision": self.revisions.get(&doc).copied().unwrap_or(1),
                        "lines": slice
                    }))
                }
                "problems.set" | "problems.clear" => Ok(json!({})),
                other => Err(format!("unexpected call: {other}")),
            }
        }

        fn get_setting(&self, id: &str) -> Option<Value> {
            self.settings.get(id).cloned()
        }

        fn subscribe(&mut self, event: &str) -> Result<(), String> {
            self.subscriptions.push(event.to_owned());
            Ok(())
        }

        fn t(&self, key: &str, args: &[&str]) -> String {
            format_i18n(&self.strings, key, args)
        }
    }

    #[test]
    fn lifecycle_subscribes_checks_caches_revision_and_clears_when_empty() {
        let mut host = MockHost {
            strings: catalog(),
            settings: HashMap::from([
                ("terms".to_owned(), json!(["e-mail → email"])),
                ("severity".to_owned(), json!("error")),
                ("match-case".to_owned(), json!(false)),
            ]),
            documents: vec![1],
            revisions: HashMap::from([(1, 4)]),
            lines: HashMap::from([(
                1,
                vec![json!({"id": 10, "text": "Send e-mail", "comment": false})],
            )]),
            subscriptions: Vec::new(),
            calls: Vec::new(),
        };

        let mut plugin = GlossaryPlugin::default();
        let commands = plugin.init(&mut host).expect("init");
        assert_eq!(commands, vec!["check"]);
        assert_eq!(
            host.subscriptions,
            vec![
                "document.changed",
                "documents.changed",
                "plugin_settings.changed"
            ]
        );
        assert!(host.calls.iter().any(|(op, p)| {
            op == "problems.set"
                && p["document"] == 1
                && p["revision"] == 4
                && p["problems"].as_array().unwrap().len() == 1
        }));

        host.calls.clear();
        plugin.on_event(&mut host, "document.changed", &json!({"document": 1}));
        assert!(!host.calls.iter().any(|(op, _)| op == "problems.set"));

        host.settings.insert("terms".to_owned(), json!([]));
        host.calls.clear();
        plugin.on_event(&mut host, "plugin_settings.changed", &json!({}));
        assert!(
            host.calls
                .iter()
                .any(|(op, p)| op == "problems.clear" && p["document"] == 1)
        );
    }
}
