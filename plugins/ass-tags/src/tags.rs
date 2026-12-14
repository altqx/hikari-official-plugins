use serde::Serialize;

const FADES: &[(u32, u32)] = &[(200, 200), (300, 300), (500, 500), (0, 500), (500, 0)];

const NAMES: &[&str] = &[
    "fscx", "fscy", "bord", "shad", "blur", "move", "fsp", "fad", "frz", "pos", "org", "kf", "ko",
    "fn", "fs", "fr", "be", "an", "k", "K", "b", "i",
];

fn key_of(name: &str) -> &str {
    match name {
        "fr" => "frz",
        "kf" | "ko" | "K" => "k",
        other => other,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CompletionItem {
    pub label: String,
    pub insert: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<bool>,
    pub from: usize,
    pub to: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HoverInfo {
    pub text: String,
    pub from: usize,
    pub to: usize,
}

pub fn units_of(text: &str, bytes: usize) -> usize {
    let limit = bytes.min(text.len());
    let mut units = 0;
    for &b in &text.as_bytes()[..limit] {
        if !(0x80..0xC0).contains(&b) {
            units += if b >= 0xF0 { 2 } else { 1 };
        }
    }
    units
}

pub fn bytes_of(text: &str, units: usize) -> usize {
    let bytes = text.as_bytes();
    let mut seen = 0;
    let mut i = 0;
    while seen < units && i < bytes.len() {
        let b = bytes[i];
        let length = if b < 0x80 {
            1
        } else if b < 0xE0 {
            2
        } else if b < 0xF0 {
            3
        } else {
            4
        };
        seen += if length == 4 { 2 } else { 1 };
        i += length;
    }
    i.min(bytes.len())
}

fn in_block(before: &str) -> bool {
    let open = before.rfind('{');
    let close = before.rfind('}');
    match (open, close) {
        (Some(o), Some(c)) => c < o,
        (Some(_), None) => true,
        _ => false,
    }
}

fn fades(args: &str, offset: usize, t: &dyn Fn(&str, &[&str]) -> String) -> Vec<CompletionItem> {
    let from = offset.saturating_sub(args.len());
    let mut items = Vec::new();
    if args.is_empty() {
        items.push(CompletionItem {
            label: t("fade-snippet", &[]),
            insert: "${1:200},${2:200})".to_owned(),
            detail: None,
            snippet: Some(true),
            from,
            to: offset,
        });
    }
    for &(in_ms, out_ms) in FADES {
        let in_str = in_ms.to_string();
        let out_str = out_ms.to_string();
        let insert = format!("{in_str},{out_str})");
        if insert.starts_with(args) {
            items.push(CompletionItem {
                label: format!("{in_str},{out_str}"),
                insert,
                detail: Some(t("fade-preset", &[&in_str, &out_str])),
                snippet: None,
                from,
                to: offset,
            });
        }
    }
    items
}

fn fonts(
    name: &str,
    offset: usize,
    t: &dyn Fn(&str, &[&str]) -> String,
    style_fonts: &mut dyn FnMut() -> Vec<String>,
) -> Vec<CompletionItem> {
    let from = offset.saturating_sub(units_of(name, name.len()));
    let typed = name.to_lowercase();
    let detail = t("font", &[]);
    let mut items = Vec::new();
    for font in style_fonts() {
        if font.to_lowercase().starts_with(&typed) {
            items.push(CompletionItem {
                label: font.clone(),
                insert: font,
                detail: Some(detail.clone()),
                snippet: None,
                from,
                to: offset,
            });
        }
    }
    items
}

pub fn complete(
    text: &str,
    offset: usize,
    t: &dyn Fn(&str, &[&str]) -> String,
    style_fonts: &mut dyn FnMut() -> Vec<String>,
) -> Option<Vec<CompletionItem>> {
    let before = &text[..bytes_of(text, offset)];
    if !in_block(before) {
        return None;
    }
    let slash = before.rfind('\\')?;
    let after = &before[slash + 1..];
    if after.contains('}') {
        return None;
    }
    if let Some(args) = after.strip_prefix("fad(")
        && args.bytes().all(|b| b.is_ascii_digit() || b == b',')
    {
        return Some(fades(args, offset, t));
    }
    if let Some(name) = after.strip_prefix("fn") {
        return Some(fonts(name, offset, t, style_fonts));
    }
    None
}

fn format_number(n: f64) -> String {
    let normalized = if n == 0.0 { 0.0 } else { n };
    format!("{normalized}")
}

fn numbers(args: &str, count: usize) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for part in args.split(',') {
        let value = part.trim().parse::<f64>().ok()?;
        if !value.is_finite() {
            return None;
        }
        out.push(format_number(value));
    }
    (out.len() >= count).then_some(out)
}

fn describe(name: &str, arg: &str, t: &dyn Fn(&str, &[&str]) -> String) -> Option<String> {
    let key = key_of(name);
    if key == "fn" {
        return (!arg.is_empty()).then(|| t("fn", &[arg]));
    }
    if matches!(key, "fad" | "pos" | "org" | "move") {
        let inner = arg
            .strip_prefix('(')
            .map(|rest| rest.strip_suffix(')').unwrap_or(rest))?;
        let need = if key == "move" { 4 } else { 2 };
        let n = numbers(inner, need)?;
        let refs: Vec<&str> = n.iter().take(need).map(String::as_str).collect();
        return Some(t(key, &refs));
    }
    let value = arg.trim().parse::<f64>().ok()?;
    if !value.is_finite() {
        return None;
    }
    if key == "b" || key == "i" {
        let state = if value == 1.0 {
            t("on", &[])
        } else if value == 0.0 {
            t("off", &[])
        } else {
            arg.to_owned()
        };
        return Some(t(key, &[&state]));
    }
    if key == "k" {
        let ms = (value * 10.0).floor() as i64;
        let ms_str = ms.to_string();
        return Some(t("k", &[&ms_str]));
    }
    if key == "an" && (!(1.0..=9.0).contains(&value) || value.fract() != 0.0) {
        return None;
    }
    Some(t(key, &[arg]))
}

pub fn hover(text: &str, offset: usize, t: &dyn Fn(&str, &[&str]) -> String) -> Option<HoverInfo> {
    let at = bytes_of(text, offset);
    if at >= text.len() {
        return None;
    }
    let ch_len = text[at..].chars().next()?.len_utf8();
    let before = &text[..at + ch_len];
    if !in_block(before) {
        return None;
    }
    let start = before.rfind('\\')?;
    let rest = &text[start + 1..];
    let tag_len = rest.find(['\\', '}']).unwrap_or(rest.len());
    let tag = &rest[..tag_len];
    if at > start + tag.len() {
        return None;
    }
    for &name in NAMES {
        if let Some(arg) = tag.strip_prefix(name) {
            let about = describe(name, arg, t)?;
            return Some(HoverInfo {
                text: about,
                from: units_of(text, start),
                to: units_of(text, start + 1 + tag.len()),
            });
        }
    }
    None
}
