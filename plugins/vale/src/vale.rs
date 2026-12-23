use hikari_plugin_api::Value;
use serde::Serialize;

pub const SEPARATOR: &str = "\n\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub from: usize,
    pub to: usize,
    pub check: String,
    pub message: String,
    pub severity: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub line: u64,
    pub field: &'static str,
    pub from: usize,
    pub to: usize,
    pub severity: &'static str,
    pub message: String,
    pub code: String,
}

pub fn is_checked(line: &Value) -> bool {
    let text = |field: &str| line.get(field).and_then(Value::as_str);
    let is_karaoke_source =
        text("effect").is_some_and(|e| e.trim().eq_ignore_ascii_case("karaoke"));
    text("includedFrom").is_none()
        && match text("kind") {
            Some("line") => true,
            Some("comment") => !is_karaoke_source,
            _ => false,
        }
}

/// One space per character for each override block and each `\N`, `\n` and `\h`,
/// so Vale's character columns are the Line's.
pub fn blank_tags(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '{'
            && let Some(len) = chars[i..].iter().position(|&c| c == '}')
        {
            out.extend(std::iter::repeat_n(' ', len + 1));
            i += len + 1;
        } else if c == '\\' && matches!(chars.get(i + 1), Some('N' | 'n' | 'h')) {
            out.push_str("  ");
            i += 2;
        } else {
            out.push(if c == '\r' || c == '\n' { ' ' } else { c });
            i += 1;
        }
    }
    out
}

pub fn severity(vale: &str) -> &'static str {
    match vale {
        "error" => "error",
        "warning" => "warning",
        _ => "info",
    }
}

pub fn chunks(texts: &[String], max_bytes: usize) -> Vec<&[String]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut size = 0;
    for (i, text) in texts.iter().enumerate() {
        let len = text.len() + SEPARATOR.len();
        if i > start && size + len > max_bytes {
            out.push(&texts[start..i]);
            start = i;
            size = 0;
        }
        size += len;
    }
    if start < texts.len() {
        out.push(&texts[start..]);
    }
    out
}

/// Why Vale gave no alerts, and the style or config file and line it stopped at, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub why: String,
    pub place: Option<(String, u64)>,
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self { why, place: None }
    }
}

/// The error Vale prints as JSON: a style file is named with its style, such as `Harper/APart.yml`.
fn read_failure(output: &str) -> Option<Failure> {
    let failed: Value = serde_json::from_str(output).ok()?;
    failed.get("Code")?;
    let text = failed.get("Text").and_then(Value::as_str).unwrap_or("");
    let why = text.lines().next().unwrap_or("");
    let path = failed.get("Path").and_then(Value::as_str).unwrap_or("");
    let line = failed.get("Line").and_then(Value::as_u64).unwrap_or(0);
    let mut names = path.rsplit(['/', '\\']);
    let file = names.next().unwrap_or("");
    let place = match names.next() {
        Some(style) if file.ends_with(".yml") || file.ends_with(".yaml") => {
            format!("{style}/{file}")
        }
        _ => file.to_owned(),
    };
    Some(Failure {
        why: why.trim_end_matches('.').to_owned(),
        place: (!place.is_empty() && line > 0).then_some((place, line)),
    })
}

/// Reads `vale --output=JSON` run on `texts` joined by [`SEPARATOR`]: the alerts of each text,
/// in character columns. Alerts that leave their text are dropped.
pub fn read_run(
    exit_code: i64,
    stdout: &str,
    stderr: &str,
    texts: &[String],
) -> Result<Vec<Vec<Alert>>, Failure> {
    if let Some(failure) = read_failure(stdout).or_else(|| read_failure(stderr)) {
        return Err(failure);
    }
    let files = match serde_json::from_str(stdout) {
        Ok(Value::Object(files)) if matches!(exit_code, 0 | 1) => files,
        _ => {
            let why = stderr.trim();
            return Err(Failure::from(if why.is_empty() {
                format!("exit code {exit_code}")
            } else {
                why.to_owned()
            }));
        }
    };
    let lengths: Vec<usize> = texts.iter().map(|t| t.chars().count()).collect();
    let mut out = vec![Vec::new(); texts.len()];
    for alert in files.values().filter_map(Value::as_array).flatten() {
        let Some(line) = alert.get("Line").and_then(Value::as_u64) else {
            continue;
        };
        let Some([start, end]) = alert
            .get("Span")
            .and_then(Value::as_array)
            .and_then(|s| Some([s.first()?.as_u64()?, s.get(1)?.as_u64()?]))
        else {
            continue;
        };
        if line == 0 || (line - 1) % 2 != 0 {
            continue;
        }
        let index = ((line - 1) / 2) as usize;
        let (Some(&len), Ok(start), Ok(end)) = (
            lengths.get(index),
            usize::try_from(start),
            usize::try_from(end),
        ) else {
            continue;
        };
        if start == 0 || start > end || end > len {
            continue;
        }
        let text = |key: &str| alert.get(key).and_then(Value::as_str).unwrap_or("").trim();
        out[index].push(Alert {
            from: start - 1,
            to: end,
            check: text("Check").to_owned(),
            message: text("Message").to_owned(),
            severity: severity(text("Severity")),
        });
    }
    Ok(out)
}

fn utf16_offset(text: &str, chars: usize) -> usize {
    text.chars().take(chars).map(char::len_utf16).sum()
}

fn capped(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

pub fn problem(line: u64, field: &'static str, text: &str, alert: &Alert) -> Problem {
    let code = if alert.check.is_empty() {
        "vale".to_owned()
    } else {
        capped(&alert.check, 64)
    };
    let message = if alert.message.is_empty() {
        code.clone()
    } else {
        capped(&alert.message, 500)
    };
    Problem {
        line,
        field,
        from: utf16_offset(text, alert.from),
        to: utf16_offset(text, alert.to),
        severity: alert.severity,
        message,
        code,
    }
}

pub fn clean_path(path: &str) -> Option<String> {
    let path = path.trim().replace('\\', "/");
    if path.starts_with('/') || path.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The `StylesPath` of a `.vale.ini` at `config` inside a folder, as a path inside that folder.
/// `Ok(None)` when the file names none; the `StylesPath` as written when it leaves the folder.
pub fn styles_path(ini: &str, config: &str) -> Result<Option<String>, String> {
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            break;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "StylesPath" {
            continue;
        }
        let value = value.trim().trim_matches('"');
        let dir = config.rsplit_once('/').map_or("", |(dir, _)| dir);
        return clean_path(&format!("{dir}/{value}"))
            .map(Some)
            .ok_or_else(|| value.to_owned());
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_files_own_lines_and_comments_are_checked() {
        let line = |kind: &str, from: Value, effect: &str| serde_json::json!({ "kind": kind, "includedFrom": from, "effect": effect });
        let own = |kind| line(kind, Value::Null, "");
        assert!(is_checked(&own("line")) && is_checked(&own("comment")));
        for kind in ["karaoke", "karaoke_part", "generated", "template", "group"] {
            assert!(!is_checked(&own(kind)), "{kind}");
        }
        assert!(!is_checked(&line("line", "op.hss".into(), "")));
        assert!(!is_checked(&line("comment", Value::Null, "karaoke")));
    }

    #[test]
    fn alerts_map_to_their_line_and_utf16_range_with_tags_blanked() {
        let lines = [
            "{\\i1}We did it{\\i0} in order to win!!",
            "café 😀 {\\c&H0000FF&}é\\Nthe the end",
            "e\u{301} 👍🏽 in order to",
        ];
        let texts: Vec<String> = lines.iter().map(|l| blank_tags(l)).collect();
        assert_eq!(
            texts[1],
            format!("café 😀 {}é  the the end", " ".repeat(13))
        );

        let stdout = r#"{"stdin.txt": [
            {"Span": [21, 31], "Check": "HikariSub.Wordiness", "Message": "Use 'to' instead of 'in order to'; a subtitle has little room.", "Severity": "suggestion", "Line": 1},
            {"Span": [36, 37], "Check": "HikariSub.Punctuation", "Message": "'!!' repeats a punctuation mark.", "Severity": "warning", "Line": 1},
            {"Span": [1, 9], "Check": "Probe.Space", "Message": "Crosses into the gap.", "Severity": "suggestion", "Line": 2},
            {"Span": [24, 30], "Check": "Vale.Repetition", "Message": "'the' is repeated!", "Severity": "error", "Line": 3},
            {"Span": [7, 17], "Check": "HikariSub.Wordiness", "Message": "Use 'to' instead of 'in order to'; a subtitle has little room.", "Severity": "suggestion", "Line": 5},
            {"Span": [16, 18], "Check": "Probe.Late", "Message": "Runs past the text.", "Severity": "warning", "Line": 5}
        ]}"#;
        let alerts = read_run(1, stdout, "", &texts).expect("parsed");

        let found: Vec<(u64, String, &str, String)> = alerts
            .iter()
            .enumerate()
            .flat_map(|(i, found)| {
                found.iter().map(move |a| {
                    let p = problem(i as u64 + 10, "text", lines[i], a);
                    let units: Vec<u16> = lines[i].encode_utf16().collect();
                    let covered = String::from_utf16(&units[p.from..p.to]).expect("whole chars");
                    (p.line, covered, p.severity, p.code)
                })
            })
            .collect();
        assert_eq!(
            found,
            vec![
                (
                    10,
                    "in order to".to_owned(),
                    "info",
                    "HikariSub.Wordiness".to_owned()
                ),
                (
                    10,
                    "!!".to_owned(),
                    "warning",
                    "HikariSub.Punctuation".to_owned()
                ),
                (
                    11,
                    "the the".to_owned(),
                    "error",
                    "Vale.Repetition".to_owned()
                ),
                (
                    12,
                    "in order to".to_owned(),
                    "info",
                    "HikariSub.Wordiness".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn vale_levels_become_problem_severities_and_errors_name_their_file() {
        assert_eq!(
            ["error", "warning", "suggestion", ""].map(severity),
            ["error", "warning", "info", "info"]
        );
        let texts = vec!["x".to_owned()];
        assert_eq!(
            read_run(
                2,
                r#"{"Line": 0, "Path": "", "Text": "path 'x' does not exist", "Code": "E100", "Span": 0}"#,
                "",
                &texts
            ),
            Err("path 'x' does not exist".to_owned().into())
        );
        for (path, place) in [
            ("/vale/styles/Harper/APart.yml", "Harper/APart.yml"),
            (r"C:\\vale\\styles\\Harper\\APart.yml", "Harper/APart.yml"),
            ("/vale/.vale.ini", ".vale.ini"),
        ] {
            let error = format!(
                r#"{{"Line": 12, "Path": "{path}", "Text": "has invalid keys: 'setup'", "Code": "E201", "Span": 1}}"#
            );
            let failure = read_run(2, "", &error, &texts).expect_err("Vale stopped");
            assert_eq!(failure.why, "has invalid keys: 'setup'");
            assert_eq!(failure.place, Some((place.to_owned(), 12)));
        }
        assert_eq!(read_run(0, "{}", "", &texts), Ok(vec![Vec::new()]));
    }
}
