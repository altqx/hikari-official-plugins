pub mod tags;

use std::collections::HashSet;

use hikari_plugin_api::{Value, json};

pub trait Host {
    fn call(&self, operation: &str, params: Value) -> Result<Value, String>;
    fn t(&self, key: &str, args: &[&str]) -> String;
}

fn style_fonts(host: &dyn Host, document: Option<&Value>) -> Vec<String> {
    let params = match document {
        Some(doc) if !doc.is_null() => json!({ "document": doc }),
        _ => json!({}),
    };
    let Ok(listed) = host.call("styles.list", params) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(styles) = listed.get("styles").and_then(Value::as_array) {
        for style in styles {
            if let Some(font) = style.get("fontname").and_then(Value::as_str)
                && !font.is_empty()
                && seen.insert(font.to_owned())
            {
                out.push(font.to_owned());
            }
        }
    }
    out
}

pub fn handle_completion(host: &dyn Host, request: &Value) -> Option<Value> {
    let text = request.get("text").and_then(Value::as_str)?;
    let offset = request.get("offset").and_then(Value::as_u64)? as usize;
    let document = request.get("document");
    let t = |key: &str, args: &[&str]| host.t(key, args);
    let mut fetch_fonts = || style_fonts(host, document);
    tags::complete(text, offset, &t, &mut fetch_fonts).map(|items| json!(items))
}

pub fn handle_hover(host: &dyn Host, request: &Value) -> Option<Value> {
    let text = request.get("text").and_then(Value::as_str)?;
    let offset = request.get("offset").and_then(Value::as_u64)? as usize;
    let t = |key: &str, args: &[&str]| host.t(key, args);
    tags::hover(text, offset, &t).map(|info| json!(info))
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::{Host, handle_completion, handle_hover};
    use hikari_plugin_api::{HikariPlugin, InitContext, Value, call, i18n};

    struct WasmHost;

    impl Host for WasmHost {
        fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
            call(operation, params).map_err(|e| e.message)
        }

        fn t(&self, key: &str, args: &[&str]) -> String {
            let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
            i18n::t(key, &owned)
        }
    }

    struct AssTagsPlugin;

    impl HikariPlugin for AssTagsPlugin {
        fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }

        fn provide_completion(request: Value) -> Result<Option<Value>, String> {
            Ok(handle_completion(&WasmHost, &request))
        }

        fn provide_hover(request: Value) -> Result<Option<Value>, String> {
            Ok(handle_hover(&WasmHost, &request))
        }
    }

    hikari_plugin_api::export_plugin!(AssTagsPlugin);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use super::{Host, handle_completion, handle_hover, tags};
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

    fn labels(items: Option<Vec<tags::CompletionItem>>) -> Vec<String> {
        items
            .unwrap_or_default()
            .into_iter()
            .map(|item| item.label)
            .collect()
    }

    fn sample_fonts() -> Vec<String> {
        vec![
            "Arial".to_owned(),
            "Noto Sans".to_owned(),
            "Arial Black".to_owned(),
        ]
    }

    #[test]
    fn offsets_count_utf16_units_both_ways() {
        let text = "é😀{\\b1}";
        let prefix = "é😀";
        assert_eq!(tags::units_of(text, prefix.len()), 3);
        assert_eq!(tags::bytes_of(text, 3), prefix.len());
    }

    #[test]
    fn fade_arguments_offer_a_snippet_and_presets_after_fad_open() {
        let strings = catalog();
        let t = |key: &str, args: &[&str]| format_i18n(&strings, key, args);
        let mut fonts = sample_fonts;
        let items = tags::complete("{\\fad(}", 6, &t, &mut fonts).expect("fade completions");
        assert_eq!(
            items[0],
            tags::CompletionItem {
                label: "Fade in and out".to_owned(),
                insert: "${1:200},${2:200})".to_owned(),
                detail: None,
                snippet: Some(true),
                from: 6,
                to: 6,
            }
        );
        assert_eq!(
            items[1],
            tags::CompletionItem {
                label: "200,200".to_owned(),
                insert: "200,200)".to_owned(),
                detail: Some("200 ms in, 200 ms out".to_owned()),
                snippet: None,
                from: 6,
                to: 6,
            }
        );
        assert_eq!(items.len(), 6);
    }

    #[test]
    fn typed_fade_digits_narrow_presets_and_widen_range() {
        let strings = catalog();
        let t = |key: &str, args: &[&str]| format_i18n(&strings, key, args);
        let mut fonts = sample_fonts;
        let items = tags::complete("{\\fad(5}", 7, &t, &mut fonts);
        assert_eq!(labels(items.clone()), vec!["500,500", "500,0"]);
        assert_eq!(items.unwrap()[0].from, 6);
    }

    #[test]
    fn fn_offers_styles_fonts_starting_with_typed() {
        let strings = catalog();
        let t = |key: &str, args: &[&str]| format_i18n(&strings, key, args);
        let mut fonts = sample_fonts;
        assert_eq!(
            labels(tags::complete("{\\fn}", 4, &t, &mut fonts)),
            vec!["Arial", "Noto Sans", "Arial Black"]
        );
        let items = tags::complete("x😀{\\fnar}", 9, &t, &mut fonts).expect("font completions");
        assert_eq!(labels(Some(items.clone())), vec!["Arial", "Arial Black"]);
        assert_eq!(items[0].from, 7);
        assert_eq!(items[0].to, 9);
        assert_eq!(items[0].detail.as_deref(), Some("A Style's font"));
    }

    #[test]
    fn nothing_offered_outside_override_block() {
        let strings = catalog();
        let t = |key: &str, args: &[&str]| format_i18n(&strings, key, args);
        let mut fonts = sample_fonts;
        assert_eq!(tags::complete("\\fad(", 5, &t, &mut fonts), None);
        assert_eq!(tags::complete("{\\b1}\\fn", 8, &t, &mut fonts), None);
        assert_eq!(tags::complete("{\\b1}", 4, &t, &mut fonts), None);
    }

    #[test]
    fn hover_explains_tag_under_pointer_with_range() {
        let strings = catalog();
        let t = |key: &str, args: &[&str]| format_i18n(&strings, key, args);
        let text = "{\\b1\\fad(200,300)\\fnNoto Sans}Hi";
        assert_eq!(
            tags::hover(text, 6, &t),
            Some(tags::HoverInfo {
                text: "Fade: 200 ms in, 300 ms out".to_owned(),
                from: 4,
                to: 17,
            })
        );
        assert_eq!(
            tags::hover(text, 2, &t),
            Some(tags::HoverInfo {
                text: "Bold: on".to_owned(),
                from: 1,
                to: 4,
            })
        );
        assert_eq!(
            tags::hover(text, 20, &t),
            Some(tags::HoverInfo {
                text: "Font: Noto Sans".to_owned(),
                from: 17,
                to: 29,
            })
        );
    }

    #[test]
    fn hovers_read_numbers_karaoke_and_aliases() {
        let strings = catalog();
        let t = |key: &str, args: &[&str]| format_i18n(&strings, key, args);
        assert_eq!(
            tags::hover("{\\fscx120}", 2, &t).unwrap().text,
            "Width: 120%"
        );
        assert_eq!(
            tags::hover("{\\fs40}", 2, &t).unwrap().text,
            "Font size: 40"
        );
        assert_eq!(
            tags::hover("{\\fr45}", 2, &t).unwrap().text,
            "Rotation: 45°"
        );
        assert_eq!(
            tags::hover("{\\kf35}", 2, &t).unwrap().text,
            "Karaoke: 350 ms"
        );
        assert_eq!(tags::hover("{\\i0}", 2, &t).unwrap().text, "Italic: off");
        assert_eq!(
            tags::hover("{\\move(1,2,3,4)}", 2, &t).unwrap().text,
            "Move from 1, 2 to 3, 4"
        );
        assert_eq!(
            tags::hover("{\\an7}", 2, &t).unwrap().text,
            "Alignment: numpad 7"
        );
    }

    #[test]
    fn no_hover_off_tag_unknown_tag_or_bad_arguments() {
        let strings = catalog();
        let t = |key: &str, args: &[&str]| format_i18n(&strings, key, args);
        assert_eq!(tags::hover("{\\b1}Hi", 6, &t), None);
        assert_eq!(tags::hover("{\\b1}", 4, &t), None);
        assert_eq!(tags::hover("{\\frx10}", 2, &t), None);
        assert_eq!(tags::hover("{\\iclip(1,2,3,4)}", 2, &t), None);
        assert_eq!(tags::hover("{\\an12}", 2, &t), None);
        assert_eq!(tags::hover("{\\pos(1)}", 2, &t), None);
        assert_eq!(tags::hover("{\\xyz}", 2, &t), None);
        assert_eq!(tags::hover("", 0, &t), None);
    }

    struct MockHost {
        strings: HashMap<String, String>,
        styles: Value,
        calls: RefCell<Vec<(String, Value)>>,
    }

    impl Host for MockHost {
        fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
            self.calls.borrow_mut().push((operation.to_owned(), params));
            Ok(self.styles.clone())
        }

        fn t(&self, key: &str, args: &[&str]) -> String {
            format_i18n(&self.strings, key, args)
        }
    }

    #[test]
    fn provider_handlers_deduplicate_fonts_and_only_query_styles_for_fn() {
        let host = MockHost {
            strings: catalog(),
            styles: json!({
                "styles": [
                    {"fontname": "Arial"},
                    {"fontname": ""},
                    {"fontname": "Arial"},
                    {"fontname": "Noto Sans"}
                ]
            }),
            calls: RefCell::new(Vec::new()),
        };
        let fad_res = handle_completion(
            &host,
            &json!({"document": 3, "text": "{\\fad(}", "offset": 6}),
        );
        assert!(fad_res.is_some());
        assert!(host.calls.borrow().is_empty());

        let fn_res = handle_completion(
            &host,
            &json!({"document": 3, "text": "{\\fn}", "offset": 4}),
        )
        .expect("font list");
        let arr = fn_res.as_array().expect("array");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["label"], "Arial");
        assert_eq!(arr[1]["label"], "Noto Sans");
        assert_eq!(
            host.calls.borrow().as_slice(),
            &[("styles.list".to_owned(), json!({"document": 3}))]
        );

        let hover_res = handle_hover(&host, &json!({"text": "{\\fad(200,300)}", "offset": 3}));
        assert_eq!(
            hover_res,
            Some(json!({"text": "Fade: 200 ms in, 300 ms out", "from": 1, "to": 14}))
        );
    }
}
