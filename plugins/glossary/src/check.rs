use hikari_plugin_api::Value;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub avoid: String,
    pub prefer: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub from: usize,
    pub to: usize,
    pub avoid: String,
    pub prefer: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub id: u64,
    pub text: String,
    pub comment: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TextEdit {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct QuickFix {
    pub title: String,
    pub edits: Vec<TextEdit>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub line: u64,
    pub from: usize,
    pub to: usize,
    pub severity: String,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixes: Option<Vec<QuickFix>>,
}

pub fn rules(rows: &[Value]) -> Vec<Rule> {
    let mut out = Vec::new();
    for row in rows {
        let Some(text) = row.as_str() else {
            continue;
        };
        let (raw_avoid, raw_prefer) = text
            .split_once('→')
            .or_else(|| text.split_once("->"))
            .unwrap_or((text, ""));
        let avoid = raw_avoid.trim();
        let prefer = raw_prefer.trim();
        if !avoid.is_empty() {
            out.push(Rule {
                avoid: avoid.to_owned(),
                prefer: (!prefer.is_empty()).then(|| prefer.to_owned()),
            });
        }
    }
    out.sort_by(|a, b| {
        b.avoid
            .len()
            .cmp(&a.avoid.len())
            .then_with(|| a.avoid.cmp(&b.avoid))
    });
    out
}

fn plain(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut masked = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(rel_end) = bytes[i + 1..].iter().position(|&b| b == b'}')
        {
            let block_len = rel_end + 2;
            masked.resize(masked.len() + block_len, b' ');
            i += block_len;
            continue;
        }
        masked.push(bytes[i]);
        i += 1;
    }

    let mut j = 0;
    while j + 1 < masked.len() {
        if masked[j] == b'\\' && matches!(masked[j + 1], b'N' | b'n' | b'h') {
            masked[j] = b' ';
            masked[j + 1] = b' ';
            j += 2;
        } else {
            j += 1;
        }
    }

    String::from_utf8(masked).expect("ASCII space masking preserves UTF-8")
}

fn is_word_byte(bytes: &[u8], at: Option<usize>) -> bool {
    at.and_then(|i| bytes.get(i))
        .is_some_and(|&b| b >= 0x80 || b.is_ascii_alphanumeric() || b == b'_')
}

fn utf16(text: &str, bytes: usize) -> usize {
    let limit = bytes.min(text.len());
    let mut units = 0;
    for &b in &text.as_bytes()[..limit] {
        if !(0x80..0xC0).contains(&b) {
            units += if b >= 0xF0 { 2 } else { 1 };
        }
    }
    units
}

fn cased(found: &str, prefer: &str) -> String {
    let bytes = found.as_bytes();
    let starts_upper = bytes.first().is_some_and(u8::is_ascii_uppercase);
    if starts_upper
        && bytes
            .iter()
            .all(|b| b.is_ascii_uppercase() || !b.is_ascii_alphabetic())
        && bytes
            .windows(2)
            .any(|w| w[0].is_ascii_uppercase() && w[1].is_ascii_uppercase())
    {
        return prefer.to_ascii_uppercase();
    }
    if starts_upper {
        let mut out = prefer.as_bytes().to_vec();
        if let Some(first) = out.first_mut() {
            first.make_ascii_uppercase();
        }
        return String::from_utf8(out).expect("ASCII uppercase preserves UTF-8");
    }
    prefer.to_owned()
}

fn find_bytes(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if needle.is_empty() || start + needle.len() > haystack.len() {
        return None;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|pos| start + pos)
}

pub fn find(text: &str, rules: &[Rule], match_case: bool) -> Vec<Hit> {
    let mut hay = plain(text);
    if !match_case {
        hay.make_ascii_lowercase();
    }
    let hay_bytes = hay.as_bytes();
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut found = Vec::new();

    for rule in rules {
        let needle_owned;
        let needle = if match_case {
            rule.avoid.as_str()
        } else {
            needle_owned = rule.avoid.to_ascii_lowercase();
            needle_owned.as_str()
        };
        let needle_bytes = needle.as_bytes();
        let mut start = 0;
        while let Some(s) = find_bytes(hay_bytes, needle_bytes, start) {
            let e = s + needle_bytes.len();
            start = s + 1;
            let overlaps = taken.iter().any(|&(ts, te)| s < te && e > ts);
            let before = s.checked_sub(1);
            if !overlaps && !is_word_byte(hay_bytes, before) && !is_word_byte(hay_bytes, Some(e)) {
                taken.push((s, e));
                let original = &text[s..e];
                found.push(Hit {
                    from: utf16(text, s),
                    to: utf16(text, e),
                    avoid: original.to_owned(),
                    prefer: rule.prefer.as_deref().map(|p| cased(original, p)),
                });
            }
        }
    }

    found.sort_by_key(|h| h.from);
    found
}

pub fn problems(
    lines: &[Line],
    rules: &[Rule],
    match_case: bool,
    severity: &str,
    t: &dyn Fn(&str, &[&str]) -> String,
    most: usize,
) -> Vec<Problem> {
    let mut out = Vec::new();
    for line in lines {
        if line.comment {
            continue;
        }
        for hit in find(&line.text, rules, match_case) {
            if out.len() >= most {
                return out;
            }
            let (message, fixes) = match hit.prefer {
                Some(prefer) => (
                    t("use", &[&prefer, &hit.avoid]),
                    Some(vec![QuickFix {
                        title: t("fix", &[&prefer]),
                        edits: vec![TextEdit {
                            from: hit.from,
                            to: hit.to,
                            insert: prefer,
                        }],
                    }]),
                ),
                None => (t("avoid", &[&hit.avoid]), None),
            };
            out.push(Problem {
                line: line.id,
                from: hit.from,
                to: hit.to,
                severity: severity.to_owned(),
                code: "glossary".to_owned(),
                message,
                fixes,
            });
        }
    }
    out
}
