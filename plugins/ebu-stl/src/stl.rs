use std::collections::HashMap;

use crate::text::{self, Cell, StyleInfo};

const TEXT_BYTES: usize = 112;
const ITALIC_ON: u8 = 128;
const ITALIC_OFF: u8 = 129;
const UNDERLINE_ON: u8 = 130;
const UNDERLINE_OFF: u8 = 131;
const DOUBLE_HEIGHT: u8 = 13;
const START_BOX: [u8; 2] = [11, 11];
const END_BOX: [u8; 2] = [10, 10];
const NEW_ROW: [u8; 2] = [138, 138];
const UNUSED_SPACE: u8 = 143;
const LAST_ROW: u8 = 23;
const BOTTOM_MARGIN: u8 = 2;
const ROWS_PER_ROW: u8 = 2;

#[derive(Clone, Debug, Default)]
pub struct InfoEntry {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub row: i64,
    pub start: i64,
    pub end: i64,
    pub style: String,
    pub text: String,
    pub comment: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub title: String,
    pub info: Vec<InfoEntry>,
    pub styles: Vec<StyleInfo>,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, Default)]
pub struct BuildOptions {
    pub frame_rate: Option<f64>,
    pub date: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub cut: Vec<i64>,
    pub unsupported: Vec<i64>,
}

// EBU Tech 3264 Appendix 3; ISO 639-1 codes and English names.
fn language_code(key: &str) -> Option<u8> {
    match key {
        "sq" | "albanian" => Some(0x01),
        "br" | "breton" => Some(0x02),
        "ca" | "catalan" => Some(0x03),
        "hr" | "croatian" => Some(0x04),
        "cy" | "welsh" => Some(0x05),
        "cs" | "czech" => Some(0x06),
        "da" | "danish" => Some(0x07),
        "de" | "german" => Some(0x08),
        "en" | "english" => Some(0x09),
        "es" | "spanish" => Some(0x0A),
        "eo" | "esperanto" => Some(0x0B),
        "et" | "estonian" => Some(0x0C),
        "eu" | "basque" => Some(0x0D),
        "fo" | "faroese" => Some(0x0E),
        "fr" | "french" => Some(0x0F),
        "fy" | "frisian" => Some(0x10),
        "ga" | "irish" => Some(0x11),
        "gd" | "gaelic" => Some(0x12),
        "gl" | "galician" => Some(0x13),
        "is" | "icelandic" => Some(0x14),
        "it" | "italian" => Some(0x15),
        "se" => Some(0x16),
        "la" | "latin" => Some(0x17),
        "lv" | "latvian" => Some(0x18),
        "lb" | "luxembourgish" => Some(0x19),
        "lt" | "lithuanian" => Some(0x1A),
        "hu" | "hungarian" => Some(0x1B),
        "mt" | "maltese" => Some(0x1C),
        "nl" | "dutch" => Some(0x1D),
        "no" | "nb" | "nn" | "norwegian" => Some(0x1E),
        "oc" | "occitan" => Some(0x1F),
        "pl" | "polish" => Some(0x20),
        "pt" | "portuguese" => Some(0x21),
        "ro" | "romanian" => Some(0x22),
        "rm" | "romansh" => Some(0x23),
        "sr" | "serbian" => Some(0x24),
        "sk" | "slovak" => Some(0x25),
        "sl" | "slovenian" => Some(0x26),
        "fi" | "finnish" => Some(0x27),
        "sv" | "swedish" => Some(0x28),
        "tr" | "turkish" => Some(0x29),
        _ => None,
    }
}

pub fn language(value: Option<&str>) -> u8 {
    let Some(raw) = value else {
        return 0;
    };
    let key = raw.trim().to_ascii_lowercase();
    if let Some(code) = language_code(&key) {
        return code;
    }
    let bytes = key.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1].is_ascii_alphabetic()
        && (bytes[2] == b'_' || bytes[2] == b'-')
        && let Some(code) = language_code(&key[..2])
    {
        return code;
    }
    0
}

pub fn timebase(frame_rate: Option<f64>) -> u32 {
    let fps = frame_rate.unwrap_or(25.0);
    if (fps - 30.0).abs() < (fps - 25.0).abs() {
        30
    } else {
        25
    }
}

fn frames(ms: i64, fps: u32) -> i64 {
    ((ms as f64) * f64::from(fps) / 1000.0 + 0.5).floor() as i64
}

fn timecode(ms: i64, fps: u32) -> [u8; 4] {
    let f = frames(ms.max(0), fps);
    let fps_i = i64::from(fps);
    let seconds = f / fps_i;
    [
        ((seconds / 3600) % 24) as u8,
        ((seconds / 60) % 60) as u8,
        (seconds % 60) as u8,
        (f % fps_i) as u8,
    ]
}

fn encode_row(row: &[Cell], unsupported: &mut bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(row.len() + 8);
    out.push(DOUBLE_HEIGHT);
    out.extend_from_slice(&START_BOX);
    let mut italic = false;
    let mut underline = false;
    for cell in row {
        if cell.italic != italic {
            out.push(if cell.italic { ITALIC_ON } else { ITALIC_OFF });
            italic = cell.italic;
        }
        if cell.underline != underline {
            out.push(if cell.underline {
                UNDERLINE_ON
            } else {
                UNDERLINE_OFF
            });
            underline = cell.underline;
        }
        if let Some(bytes) = text::encode(cell.ch) {
            out.extend_from_slice(&bytes);
        } else {
            *unsupported = true;
            out.push(b'?');
        }
    }
    if italic {
        out.push(ITALIC_OFF);
    }
    if underline {
        out.push(UNDERLINE_OFF);
    }
    out.extend_from_slice(&END_BOX);
    out
}

fn build_tti_block(
    number: u16,
    extension: u8,
    tci: [u8; 4],
    tco: [u8; 4],
    vp: u8,
    jc: u8,
    field: &[u8],
) -> Vec<u8> {
    let mut block = Vec::with_capacity(128);
    block.push(0);
    block.extend_from_slice(&number.to_le_bytes());
    block.push(extension);
    block.push(0);
    block.extend_from_slice(&tci);
    block.extend_from_slice(&tco);
    block.push(vp);
    block.push(jc);
    block.push(0);
    block.extend_from_slice(field);
    block.resize(128, UNUSED_SPACE);
    block
}

fn info_value<'a>(doc: &'a Document, key: &str) -> Option<&'a str> {
    doc.info
        .iter()
        .find(|entry| entry.key == key)
        .map(|entry| entry.value.as_str())
}

pub fn build(doc: &Document, options: &BuildOptions) -> (Vec<u8>, Report) {
    let fps = timebase(options.frame_rate);
    let styles: HashMap<&str, &StyleInfo> = doc
        .styles
        .iter()
        .map(|style| (style.name.as_str(), style))
        .collect();

    let mut lines: Vec<&Line> = doc
        .lines
        .iter()
        .filter(|line| !line.comment && line.end > line.start)
        .collect();
    lines.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.row.cmp(&b.row)));

    let mut blocks: Vec<Vec<u8>> = Vec::new();
    let mut cut: Vec<i64> = Vec::new();
    let mut unsupported_rows: Vec<i64> = Vec::new();
    let mut subtitles: usize = 0;
    let mut first: Option<[u8; 4]> = None;

    for line in lines {
        let (parsed, align) = text::parse(&line.text, styles.get(line.style.as_str()).copied());
        let mut rows = text::wrap(parsed);
        if rows.is_empty() {
            continue;
        }
        if rows.len() > text::ROWS {
            cut.push(line.row);
            rows.truncate(text::ROWS);
        }
        let mut unsupported = false;
        let mut bytes = Vec::new();
        for (idx, row) in rows.iter().enumerate() {
            if idx > 0 {
                bytes.extend_from_slice(&NEW_ROW);
            }
            bytes.extend_from_slice(&encode_row(row, &mut unsupported));
        }
        if unsupported {
            unsupported_rows.push(line.row);
        }
        let vp = if align >= 7 {
            1
        } else {
            LAST_ROW - BOTTOM_MARGIN - (rows.len() as u8 - 1) * ROWS_PER_ROW
        };
        let jc = match (align - 1).rem_euclid(3) {
            0 => 1,
            1 => 2,
            _ => 3,
        };
        let tci = timecode(line.start, fps);
        let tco = timecode(line.end, fps);
        if first.is_none() {
            first = Some(tci);
        }
        let chunks = bytes.len().div_ceil(TEXT_BYTES).max(1);
        for k in 0..chunks {
            let start = k * TEXT_BYTES;
            let end = (start + TEXT_BYTES).min(bytes.len());
            let ext = if k + 1 == chunks { 0xFF } else { k as u8 };
            blocks.push(build_tti_block(
                (subtitles % 65536) as u16,
                ext,
                tci,
                tco,
                vp,
                jc,
                &bytes[start..end],
            ));
        }
        subtitles += 1;
    }

    let lang = language(info_value(doc, "Language"));
    let date = options
        .date
        .as_deref()
        .filter(|d| d.len() == 6 && d.is_ascii())
        .unwrap_or("000000");
    let tcf = match first {
        Some([h, m, s, f]) => format!("{h:02}{m:02}{s:02}{f:02}"),
        None => "00000000".to_owned(),
    };

    let mut out = Vec::with_capacity(1024 + blocks.len() * 128);
    out.extend_from_slice(b"850");
    out.extend_from_slice(if fps == 30 { b"STL30.01" } else { b"STL25.01" });
    out.push(b'1');
    out.extend_from_slice(b"00");
    out.extend_from_slice(format!("{lang:02X}").as_bytes());
    out.extend_from_slice(&text::cp850(
        info_value(doc, "Title").unwrap_or(&doc.title),
        32,
    ));
    out.extend_from_slice(&text::cp850("", 32));
    out.extend_from_slice(&text::cp850("", 32));
    out.extend_from_slice(&text::cp850("", 32));
    out.extend_from_slice(&text::cp850(
        info_value(doc, "Translation").unwrap_or(""),
        32,
    ));
    out.extend_from_slice(&text::cp850("", 32));
    out.extend_from_slice(&text::cp850("", 16));
    out.extend_from_slice(date.as_bytes());
    out.extend_from_slice(date.as_bytes());
    out.extend_from_slice(b"00");
    out.extend_from_slice(format!("{:05}", blocks.len()).as_bytes());
    out.extend_from_slice(format!("{subtitles:05}").as_bytes());
    out.extend_from_slice(b"001");
    out.extend_from_slice(b"40");
    out.extend_from_slice(b"23");
    out.push(b'1');
    out.extend_from_slice(b"00000000");
    out.extend_from_slice(tcf.as_bytes());
    out.push(b'1');
    out.push(b'1');
    out.extend_from_slice(b"   ");
    out.extend_from_slice(&text::cp850("", 32));
    out.extend_from_slice(&text::cp850(
        info_value(doc, "Original Editing").unwrap_or(""),
        32,
    ));
    out.extend_from_slice(&text::cp850("", 32));
    out.resize(out.len() + 75 + 576, b' ');
    assert_eq!(out.len(), 1024, "GSI block must be 1024 bytes");

    for block in blocks {
        out.extend_from_slice(&block);
    }

    (
        out,
        Report {
            cut,
            unsupported: unsupported_rows,
        },
    )
}
