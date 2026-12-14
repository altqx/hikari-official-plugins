pub mod charset;
pub mod notice;
pub mod stl;
pub mod text;

use std::time::{SystemTime, UNIX_EPOCH};

use hikari_plugin_api::Value;

use crate::stl::{BuildOptions, Document, InfoEntry, Line};
use crate::text::StyleInfo;

pub trait Host {
    fn translate(&self, key: &str, args: &[String]) -> String;
    fn notify_warning(&mut self, text: &str);
    fn today_yymmdd(&self) -> Option<String>;
}

pub fn civil_yymmdd(unix_seconds: i64) -> String {
    let z = unix_seconds.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{:02}{:02}{:02}", year.rem_euclid(100), month, day)
}

pub fn system_today_yymmdd() -> Option<String> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    i64::try_from(secs).ok().map(civil_yymmdd)
}

fn flag_on(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "-1" || s == "1",
        Some(Value::Number(n)) => n.as_i64().is_some_and(|v| v == -1 || v == 1),
        _ => false,
    }
}

fn parse_i32(value: Option<&Value>) -> Option<i32> {
    match value {
        Some(Value::Number(n)) => n.as_i64().and_then(|v| i32::try_from(v).ok()),
        Some(Value::String(s)) => s.trim().parse::<i32>().ok(),
        _ => None,
    }
}

pub fn parse_document(snapshot: &Value) -> Document {
    let title = snapshot
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();

    let info = snapshot
        .get("info")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| {
                    let obj = entry.as_object()?;
                    let key = obj.get("key")?.as_str()?.to_owned();
                    let value = obj
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    Some(InfoEntry { key, value })
                })
                .collect()
        })
        .unwrap_or_default();

    let styles = snapshot
        .get("styles")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| {
                    let obj = entry.as_object()?;
                    let name = obj.get("name")?.as_str()?.to_owned();
                    Some(StyleInfo {
                        name,
                        alignment: parse_i32(obj.get("alignment")),
                        italic: flag_on(obj.get("italic")),
                        underline: flag_on(obj.get("underline")),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let lines = snapshot
        .get("lines")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .enumerate()
                .filter_map(|(idx, entry)| {
                    let obj = entry.as_object()?;
                    let row = obj
                        .get("row")
                        .and_then(Value::as_i64)
                        .unwrap_or((idx + 1) as i64);
                    let start = obj.get("start").and_then(Value::as_i64).unwrap_or(0);
                    let end = obj.get("end").and_then(Value::as_i64).unwrap_or(0);
                    let style = obj
                        .get("style")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let text = obj
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let comment = obj.get("comment").and_then(Value::as_bool).unwrap_or(false);
                    Some(Line {
                        row,
                        start,
                        end,
                        style,
                        text,
                        comment,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Document {
        title,
        info,
        styles,
        lines,
    }
}

pub fn export_with_host(
    host: &mut dyn Host,
    id: &str,
    snapshot: &Value,
    options: &Value,
) -> Result<Vec<u8>, String> {
    if id != "ebu-stl" {
        return Err("unsupported export format".to_owned());
    }
    let doc = parse_document(snapshot);
    let frame_rate = options.get("frameRate").and_then(Value::as_f64);
    let build_options = BuildOptions {
        frame_rate,
        date: host.today_yymmdd(),
    };
    let (bytes, report) = stl::build(&doc, &build_options);
    if let Some(warning) = notice::text(&report, |key, args| host.translate(key, args)) {
        host.notify_warning(&warning);
    }
    Ok(bytes)
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use hikari_plugin_api::{HikariPlugin, InitContext, Value, i18n, notify_warning};

    use crate::{Host, export_with_host, system_today_yymmdd};

    struct WasmHost;

    impl Host for WasmHost {
        fn translate(&self, key: &str, args: &[String]) -> String {
            i18n::t(key, args)
        }

        fn notify_warning(&mut self, text: &str) {
            notify_warning(true, text);
        }

        fn today_yymmdd(&self) -> Option<String> {
            system_today_yymmdd()
        }
    }

    struct EbuStlPlugin;

    impl HikariPlugin for EbuStlPlugin {
        fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }

        fn export_format(id: &str, snapshot: Value, options: Value) -> Result<Vec<u8>, String> {
            let mut host = WasmHost;
            export_with_host(&mut host, id, &snapshot, &options)
        }
    }

    hikari_plugin_api::export_plugin!(EbuStlPlugin);
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::{Value, json};

    use crate::stl::{self, BuildOptions, Document, InfoEntry, Line, Report};
    use crate::text::{self, StyleInfo};
    use crate::{Host, civil_yymmdd, export_with_host, notice, system_today_yymmdd};

    fn load_i18n() -> HashMap<String, String> {
        let raw = include_str!("../i18n/en.json");
        serde_json::from_str(raw).expect("valid i18n/en.json")
    }

    fn translate(strings: &HashMap<String, String>, key: &str, args: &[String]) -> String {
        let mut out = strings.get(key).cloned().unwrap_or_else(|| key.to_owned());
        for (idx, arg) in args.iter().enumerate() {
            out = out.replace(&format!("%{}", idx + 1), arg);
        }
        out
    }

    fn make_line(row: i64, start: i64, end: i64, body: &str) -> Line {
        Line {
            row,
            start,
            end,
            style: "Default".to_owned(),
            text: body.to_owned(),
            comment: false,
        }
    }

    fn make_doc(
        lines: Vec<Line>,
        info: Vec<InfoEntry>,
        styles: Option<Vec<StyleInfo>>,
    ) -> Document {
        Document {
            title: "episode.ass".to_owned(),
            info,
            styles: styles.unwrap_or_else(|| {
                vec![StyleInfo {
                    name: "Default".to_owned(),
                    alignment: Some(2),
                    italic: false,
                    underline: false,
                }]
            }),
            lines,
        }
    }

    fn tti(file: &[u8], n: usize) -> &[u8] {
        let at = 1024 + (n - 1) * 128;
        &file[at..at + 128]
    }

    fn text_field(block: &[u8]) -> &[u8] {
        let field = &block[16..];
        let end = field
            .iter()
            .rposition(|&b| b != 143)
            .map_or(0, |idx| idx + 1);
        &field[..end]
    }

    #[test]
    fn gsi_block_is_1024_bytes_with_header_fields_in_place() {
        let doc = make_doc(
            vec![make_line(1, 61_000, 63_500, "Hello")],
            vec![
                InfoEntry {
                    key: "Title".to_owned(),
                    value: "Pilot".to_owned(),
                },
                InfoEntry {
                    key: "Language".to_owned(),
                    value: "en_GB".to_owned(),
                },
            ],
            None,
        );
        let (file, _) = stl::build(
            &doc,
            &BuildOptions {
                frame_rate: Some(25.0),
                date: Some("261117".to_owned()),
            },
        );
        assert_eq!(file.len(), 1024 + 128);
        assert_eq!(&file[0..3], b"850");
        assert_eq!(&file[3..11], b"STL25.01");
        assert_eq!(&file[11..12], b"1");
        assert_eq!(&file[12..14], b"00");
        assert_eq!(&file[14..16], b"09");
        let mut expected_opt = b"Pilot".to_vec();
        expected_opt.resize(32, b' ');
        assert_eq!(&file[16..48], expected_opt.as_slice());
        assert_eq!(&file[224..230], b"261117");
        assert_eq!(&file[230..236], b"261117");
        assert_eq!(&file[238..243], b"00001");
        assert_eq!(&file[243..248], b"00001");
        assert_eq!(&file[248..251], b"001");
        assert_eq!(&file[251..253], b"40");
        assert_eq!(&file[253..255], b"23");
        assert_eq!(&file[255..256], b"1");
        assert_eq!(&file[256..264], b"00000000");
        assert_eq!(&file[264..272], b"00010100");
        assert_eq!(&file[272..274], b"11");
    }

    #[test]
    fn tti_block_holds_number_timecodes_position_and_boxed_double_height_text() {
        let doc = make_doc(
            vec![
                make_line(1, 1000, 2040, "Hi"),
                make_line(2, 3000, 4000, "One\\NTwo"),
            ],
            vec![],
            None,
        );
        let (file, _) = stl::build(
            &doc,
            &BuildOptions {
                frame_rate: Some(25.0),
                date: None,
            },
        );
        let first = tti(&file, 1);
        let second = tti(&file, 2);
        assert_eq!(first.len(), 128);
        assert_eq!(first[0], 0);
        assert_eq!(&first[1..3], &[0, 0]);
        assert_eq!(&second[1..3], &[1, 0]);
        assert_eq!(first[3], 255);
        assert_eq!(first[4], 0);
        assert_eq!(&first[5..9], &[0, 0, 1, 0]);
        assert_eq!(&first[9..13], &[0, 0, 2, 1]);
        assert_eq!(first[13], 21);
        assert_eq!(second[13], 19);
        assert_eq!(first[14], 2);
        assert_eq!(first[15], 0);
        assert_eq!(text_field(first), b"\x0d\x0b\x0bHi\x0a\x0a");
        assert_eq!(
            text_field(second),
            b"\x0d\x0b\x0bOne\x0a\x0a\x8a\x8a\x0d\x0b\x0bTwo\x0a\x0a"
        );
        assert_eq!(*first.last().unwrap(), 143);
    }

    #[test]
    fn an_and_style_place_subtitle_and_justify_it() {
        let mut third = make_line(3, 2000, 3000, "Right");
        third.style = "Side".to_owned();
        let doc = make_doc(
            vec![
                make_line(1, 0, 1000, "{\\an8}Top"),
                make_line(2, 1000, 2000, "{\\an1}Left"),
                third,
            ],
            vec![],
            Some(vec![
                StyleInfo {
                    name: "Default".to_owned(),
                    alignment: Some(2),
                    italic: false,
                    underline: false,
                },
                StyleInfo {
                    name: "Side".to_owned(),
                    alignment: Some(9),
                    italic: false,
                    underline: false,
                },
            ]),
        );
        let (file, _) = stl::build(&doc, &BuildOptions::default());
        assert_eq!(tti(&file, 1)[13], 1);
        assert_eq!(tti(&file, 1)[14], 2);
        assert_eq!(tti(&file, 2)[13], 21);
        assert_eq!(tti(&file, 2)[14], 1);
        assert_eq!(tti(&file, 3)[13], 1);
        assert_eq!(tti(&file, 3)[14], 3);
    }

    #[test]
    fn italic_and_underline_become_teletext_codes_and_close_at_row_end() {
        let mut second = make_line(2, 1000, 2000, "Whole");
        second.style = "Lean".to_owned();
        let doc = make_doc(
            vec![
                make_line(1, 0, 1000, "{\\i1}It{\\i0} and {\\u1}un\\Nder{\\r}x"),
                second,
            ],
            vec![],
            Some(vec![
                StyleInfo {
                    name: "Default".to_owned(),
                    alignment: Some(2),
                    italic: false,
                    underline: false,
                },
                StyleInfo {
                    name: "Lean".to_owned(),
                    alignment: Some(2),
                    italic: true,
                    underline: false,
                },
            ]),
        );
        let (file, _) = stl::build(&doc, &BuildOptions::default());
        assert_eq!(
            text_field(tti(&file, 1)),
            b"\x0d\x0b\x0b\x80It\x81 and \x82un\x83\x0a\x0a\x8a\x8a\x0d\x0b\x0b\x82der\x83x\x0a\x0a"
        );
        assert_eq!(
            text_field(tti(&file, 2)),
            b"\x0d\x0b\x0b\x80Whole\x81\x0a\x0a"
        );
    }

    #[test]
    fn rows_wrap_at_40_chars_and_third_row_is_cut_and_named() {
        let strings = load_i18n();
        let long = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen";
        let doc = make_doc(
            vec![
                make_line(4, 0, 1000, "short"),
                make_line(7, 1000, 2000, long),
                make_line(9, 2000, 3000, "a\\Nb"),
            ],
            vec![],
            None,
        );
        let (file, report) = stl::build(&doc, &BuildOptions::default());
        assert_eq!(
            text_field(tti(&file, 2)),
            b"\x0d\x0b\x0bone two three four five six seven eight\x0a\x0a\x8a\x8a\x0d\x0b\x0bnine ten eleven twelve thirteen fourteen\x0a\x0a"
        );
        assert_eq!(report.cut, vec![7]);
        assert_eq!(
            notice::text(&report, |k, a| translate(&strings, k, a)).as_deref(),
            Some("EBU STL holds 2 rows of 40 characters, so Line 7 was cut.")
        );

        let (_, many) = stl::build(
            &make_doc(
                vec![
                    make_line(2, 0, 1000, "a\\Nb\\Nc"),
                    make_line(5, 1000, 2000, "d\\Ne\\Nf"),
                ],
                vec![],
                None,
            ),
            &BuildOptions::default(),
        );
        assert_eq!(
            notice::text(&many, |k, a| translate(&strings, k, a)).as_deref(),
            Some("EBU STL holds 2 rows of 40 characters, so Lines 2, 5 were cut.")
        );
        assert_eq!(
            notice::text(&Report::default(), |k, a| translate(&strings, k, a)),
            None
        );
    }

    #[test]
    fn word_longer_than_row_is_split() {
        let (parsed, _) = text::parse(&"x".repeat(45), None);
        let rows = text::wrap(parsed);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 40);
        assert_eq!(rows[1].len(), 5);
    }

    #[test]
    fn characters_go_into_latin_table_with_diacritics_before_letter() {
        let strings = load_i18n();
        assert_eq!(text::encode('é').as_deref(), Some(&[194, b'e'][..]));
        assert_eq!(text::encode('Ü').as_deref(), Some(&[200, b'U'][..]));
        assert_eq!(text::encode('ç').as_deref(), Some(&[203, b'c'][..]));
        assert_eq!(text::encode('č').as_deref(), Some(&[207, b'c'][..]));
        assert_eq!(text::encode('ß').as_deref(), Some(&[251][..]));
        assert_eq!(text::encode('œ').as_deref(), Some(&[250][..]));
        assert_eq!(text::encode('$').as_deref(), Some(&[164][..]));
        assert_eq!(text::encode('#').as_deref(), Some(b"#".as_slice()));
        assert_eq!(text::encode('’').as_deref(), Some(&[185][..]));
        assert_eq!(text::encode('♪').as_deref(), Some(&[213][..]));
        assert_eq!(text::encode('漢'), None);

        let (file, report) = stl::build(
            &make_doc(vec![make_line(3, 0, 1000, "Café 漢")], vec![], None),
            &BuildOptions::default(),
        );
        assert_eq!(text_field(tti(&file, 1)), b"\x0d\x0b\x0bCaf\xc2e ?\x0a\x0a");
        assert_eq!(report.unsupported, vec![3]);
        assert_eq!(
            notice::text(&report, |k, a| translate(&strings, k, a)).as_deref(),
            Some("Line 3 has characters EBU STL can’t hold; they became “?”.")
        );
    }

    #[test]
    fn text_past_112_bytes_goes_on_in_extension_blocks() {
        let accented = format!("{}\\N{}", "é".repeat(40), "é".repeat(40));
        let (file, _) = stl::build(
            &make_doc(
                vec![
                    make_line(1, 0, 1000, &accented),
                    make_line(2, 1000, 2000, "next"),
                ],
                vec![],
                None,
            ),
            &BuildOptions::default(),
        );
        assert_eq!(file.len(), 1024 + 3 * 128);
        assert_eq!(tti(&file, 1)[3], 0);
        assert_eq!(tti(&file, 2)[3], 0xFF);
        assert_eq!(&tti(&file, 1)[1..3], &tti(&file, 2)[1..3]);
        assert_eq!(&tti(&file, 3)[1..3], &[1, 0]);
        assert_eq!(&file[238..243], b"00003");
        assert_eq!(&file[243..248], b"00002");
        assert_eq!(
            text_field(tti(&file, 1)).len() + text_field(tti(&file, 2)).len(),
            85 + 2 + 85
        );
    }

    #[test]
    fn comments_drawings_empty_and_zero_length_lines_skipped_and_sorted() {
        let mut comment_line = make_line(2, 0, 1000, "note");
        comment_line.comment = true;
        let doc = make_doc(
            vec![
                make_line(1, 5000, 6000, "late"),
                comment_line,
                make_line(3, 1000, 2000, "{\\p1}m 0 0 l 10 10{\\p0}"),
                make_line(4, 2000, 2000, "flash"),
                make_line(5, 3000, 4000, "  "),
                make_line(6, 1000, 2000, "early"),
            ],
            vec![],
            None,
        );
        let (file, _) = stl::build(&doc, &BuildOptions::default());
        assert_eq!(file.len(), 1024 + 2 * 128);
        assert_eq!(text_field(tti(&file, 1)), b"\x0d\x0b\x0bearly\x0a\x0a");
        assert_eq!(text_field(tti(&file, 2)), b"\x0d\x0b\x0blate\x0a\x0a");
    }

    #[test]
    fn timebase_is_30_near_30_fps_and_25_otherwise() {
        assert_eq!(stl::timebase(Some(29.97)), 30);
        assert_eq!(stl::timebase(Some(59.94)), 30);
        assert_eq!(stl::timebase(Some(23.976)), 25);
        assert_eq!(stl::timebase(None), 25);

        let (file, _) = stl::build(
            &make_doc(vec![make_line(1, 3_723_500, 3_724_000, "x")], vec![], None),
            &BuildOptions {
                frame_rate: Some(29.97),
                date: None,
            },
        );
        assert_eq!(&file[3..11], b"STL30.01");
        assert_eq!(&tti(&file, 1)[5..9], &[1, 2, 3, 15]);
    }

    #[test]
    fn language_comes_from_script_info_language() {
        assert_eq!(stl::language(Some("de")), 0x08);
        assert_eq!(stl::language(Some("pt_BR")), 0x21);
        assert_eq!(stl::language(Some("French")), 0x0F);
        assert_eq!(stl::language(Some("ja")), 0);
        assert_eq!(stl::language(None), 0);
    }

    #[test]
    fn gsi_text_is_cp850_cut_and_padded() {
        assert_eq!(text::cp850("Ça", 4), vec![128, b'a', b' ', b' ']);
        assert_eq!(text::cp850(&"a".repeat(40), 32), vec![b'a'; 32]);
        assert_eq!(text::cp850("漢", 2), vec![b'?', b' ']);
    }

    #[test]
    fn civil_date_formats_yymmdd() {
        assert_eq!(civil_yymmdd(0), "700101");
        assert_eq!(civil_yymmdd(951_782_400), "000229");
        assert_eq!(system_today_yymmdd().map(|d| d.len()), Some(6));
    }

    struct MockHost {
        strings: HashMap<String, String>,
        warnings: Vec<String>,
        date: Option<String>,
    }

    impl Host for MockHost {
        fn translate(&self, key: &str, args: &[String]) -> String {
            translate(&self.strings, key, args)
        }

        fn notify_warning(&mut self, text: &str) {
            self.warnings.push(text.to_owned());
        }

        fn today_yymmdd(&self) -> Option<String> {
            self.date.clone()
        }
    }

    #[test]
    fn exporter_returns_stl_bytes_and_warns_about_what_it_lost() {
        let mut host = MockHost {
            strings: load_i18n(),
            warnings: Vec::new(),
            date: Some("261117".to_owned()),
        };
        let snapshot = json!({
            "title": "episode.ass",
            "info": [],
            "styles": [{"name": "Default", "alignment": "2", "italic": "0", "underline": "0"}],
            "lines": [
                {"id": 2, "row": 2, "start": 0, "end": 1000, "style": "Default", "text": "a\\Nb\\Nc", "comment": false}
            ]
        });
        let options = json!({"frameRate": Value::Null});

        let bytes = export_with_host(&mut host, "ebu-stl", &snapshot, &options).expect("export ok");
        assert_eq!(bytes.len(), 1024 + 128);
        assert_eq!(
            host.warnings,
            vec!["EBU STL holds 2 rows of 40 characters, so Line 2 was cut."]
        );
        assert!(export_with_host(&mut host, "other", &snapshot, &options).is_err());
    }
}
