use std::collections::HashMap;

const DEFAULT_FORMAT: &[&str] = &[
    "layer", "start", "end", "style", "name", "marginl", "marginr", "marginv", "effect", "text",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub id: i64,
    pub row: usize,
    pub comment: bool,
    pub layer: i64,
    pub start: i64,
    pub end: i64,
    pub style: String,
    pub actor: String,
    pub margin_l: i64,
    pub margin_r: i64,
    pub margin_v: i64,
    pub effect: String,
    pub text: String,
}

fn parse_format(value: &str) -> Vec<String> {
    value
        .split(',')
        .filter(|part| !part.is_empty())
        .map(|part| part.trim().to_ascii_lowercase())
        .collect()
}

pub fn parse_time(text: &str) -> i64 {
    let trimmed = text.trim();
    let mut parts = trimmed.split(':');
    let (Some(h), Some(m), Some(s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return 0;
    };
    if h.is_empty()
        || !h.bytes().all(|b| b.is_ascii_digit())
        || m.is_empty()
        || !m.bytes().all(|b| b.is_ascii_digit())
        || s.is_empty()
        || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return 0;
    }
    let hours: f64 = h.parse().unwrap_or(0.0);
    let minutes: f64 = m.parse().unwrap_or(0.0);
    let seconds: f64 = s.parse().unwrap_or(0.0);
    (((hours * 60.0 + minutes) * 60.0 + seconds) * 1000.0 + 0.5).floor() as i64
}

fn parse_integer(text: Option<&str>) -> i64 {
    text.and_then(|s| s.trim().parse::<f64>().ok())
        .map_or(0, |v| v.floor() as i64)
}

fn parse_event(kind: &str, value: &str, format: &[String]) -> Line {
    let mut fields: HashMap<&str, &str> = HashMap::with_capacity(format.len());
    if !format.is_empty() {
        let mut rest = Some(value);
        for key in &format[..format.len() - 1] {
            let Some(current) = rest else {
                break;
            };
            if let Some(comma) = current.find(',') {
                fields.insert(key.as_str(), &current[..comma]);
                rest = Some(&current[comma + 1..]);
            } else {
                fields.insert(key.as_str(), current);
                rest = None;
                break;
            }
        }
        if let Some(remaining) = rest {
            fields.insert(format[format.len() - 1].as_str(), remaining);
        }
    }

    let layer = fields
        .get("layer")
        .copied()
        .or_else(|| fields.contains_key("marked").then_some("0"));

    Line {
        id: 0,
        row: 0,
        comment: kind == "comment",
        layer: parse_integer(layer),
        start: parse_time(fields.get("start").copied().unwrap_or("")),
        end: parse_time(fields.get("end").copied().unwrap_or("")),
        style: fields.get("style").copied().unwrap_or("").trim().to_owned(),
        actor: fields
            .get("name")
            .or_else(|| fields.get("actor"))
            .copied()
            .unwrap_or("")
            .trim()
            .to_owned(),
        margin_l: parse_integer(fields.get("marginl").copied()),
        margin_r: parse_integer(fields.get("marginr").copied()),
        margin_v: parse_integer(fields.get("marginv").copied()),
        effect: fields
            .get("effect")
            .copied()
            .unwrap_or("")
            .trim()
            .to_owned(),
        text: fields.get("text").copied().unwrap_or("").to_owned(),
    }
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start();
    let key_end = trimmed.bytes().take_while(u8::is_ascii_alphabetic).count();
    if key_end == 0 {
        return None;
    }
    let key = &trimmed[..key_end];
    let after_key = trimmed[key_end..].trim_start();
    let after_colon = after_key.strip_prefix(':')?;
    Some((key, after_colon.trim_start()))
}

pub fn parse_lines(text: &str) -> Option<Vec<Line>> {
    let body = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut lines = Vec::new();
    let mut section = String::new();
    let mut format: Vec<String> = DEFAULT_FORMAT.iter().map(|&s| s.to_owned()).collect();
    let mut found = false;

    for raw in body.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
            section = trimmed[1..trimmed.len() - 1].to_ascii_lowercase();
            if section == "events" {
                found = true;
            }
            continue;
        }
        if section == "events"
            && let Some((raw_key, value)) = split_key_value(line)
        {
            let key = raw_key.to_ascii_lowercase();
            if key == "format" {
                format = parse_format(value);
            } else if key == "dialogue" || key == "comment" {
                lines.push(parse_event(&key, value, &format));
            }
        }
    }

    found.then_some(lines)
}
