use crate::ass::Line;
use crate::diff::{DiffResult, LineStatus};

pub const COLOUR_ADDED: &str = "success";
pub const COLOUR_CHANGED: &str = "warning";
pub const COLOUR_REMOVED: &str = "danger";

const TOOLTIP_LIMIT: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub line: i64,
    pub colour: &'static str,
    pub tooltip: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub line: i64,
    pub row: usize,
    pub colour: &'static str,
    pub text: String,
}

pub fn utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

pub fn label(ref_name: &str) -> String {
    if ref_name.len() >= 12 && ref_name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return ref_name[..7].to_owned();
    }
    if ref_name.len() > 40 {
        return format!("{}…", utf8_prefix(ref_name, 39));
    }
    ref_name.to_owned()
}

fn fields_text<F>(t: &mut F, fields: &[&str]) -> String
where
    F: FnMut(&str, &[String]) -> String,
{
    let sep = t("field.separator", &[]);
    fields
        .iter()
        .map(|field| t(&format!("field.{field}"), &[]))
        .collect::<Vec<_>>()
        .join(&sep)
}

fn removed_phrase<F>(t: &mut F, count: usize, where_str: &str) -> String
where
    F: FnMut(&str, &[String]) -> String,
{
    if count == 1 {
        t(&format!("removed.{where_str}.one"), &[])
    } else {
        t(&format!("removed.{where_str}.many"), &[count.to_string()])
    }
}

fn describe<F>(t: &mut F, prefix: &str, ref_label: &str, status: &LineStatus) -> String
where
    F: FnMut(&str, &[String]) -> String,
{
    match status {
        LineStatus::Added => t(&format!("{prefix}added"), &[ref_label.to_owned()]),
        LineStatus::Changed { fields, moved } => {
            if fields.is_empty() {
                return t(&format!("{prefix}moved"), &[ref_label.to_owned()]);
            }
            let what = fields_text(t, fields);
            let key = if *moved {
                format!("{prefix}moved_changed")
            } else {
                format!("{prefix}changed")
            };
            t(&key, &[ref_label.to_owned(), what])
        }
    }
}

fn collect_entries<F>(
    result: &DiffResult,
    lines: &[Line],
    ref_name: Option<&str>,
    t: &mut F,
    prefix: &str,
) -> Vec<Entry>
where
    F: FnMut(&str, &[String]) -> String,
{
    let ref_label = ref_name.map(label);
    let mut out = Vec::new();
    let len = lines.len();

    for (j, line) in lines.iter().enumerate() {
        let status = result.status.get(&j);
        let above = result.removed_above.get(&j).copied();
        let below = (j + 1 == len && result.removed_below > 0).then_some(result.removed_below);

        let mut parts = Vec::new();
        let mut colour: Option<&'static str> = None;

        if let Some(st) = status {
            parts.push(describe(t, prefix, ref_label.as_deref().unwrap_or(""), st));
            colour = Some(match st {
                LineStatus::Added => COLOUR_ADDED,
                LineStatus::Changed { .. } => COLOUR_CHANGED,
            });
        }

        for (count_opt, where_str) in [(above, "above"), (below, "below")] {
            if let Some(count) = count_opt {
                let phrase = removed_phrase(t, count, where_str);
                let text = if parts.is_empty()
                    && let Some(lbl) = &ref_label
                {
                    t("removed", &[lbl.clone(), phrase])
                } else {
                    phrase
                };
                parts.push(text);
                colour = Some(COLOUR_REMOVED);
            }
        }

        if let Some(c) = colour {
            let joined = t("joined", &[]);
            out.push(Entry {
                line: line.id,
                row: j + 1,
                colour: c,
                text: parts.join(&joined),
            });
        }
    }

    out
}

pub fn build<F>(result: &DiffResult, lines: &[Line], ref_name: &str, mut t: F) -> Vec<Mark>
where
    F: FnMut(&str, &[String]) -> String,
{
    collect_entries(result, lines, Some(ref_name), &mut t, "")
        .into_iter()
        .map(|entry| Mark {
            line: entry.line,
            colour: entry.colour,
            tooltip: utf8_prefix(&entry.text, TOOLTIP_LIMIT).to_owned(),
        })
        .collect()
}

pub fn entries<F>(result: &DiffResult, lines: &[Line], mut t: F) -> Vec<Entry>
where
    F: FnMut(&str, &[String]) -> String,
{
    collect_entries(result, lines, None, &mut t, "list.")
}
