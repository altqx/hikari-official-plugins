use crate::charset;

pub const ROW_CHARS: usize = 40;
pub const ROWS: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StyleInfo {
    pub name: String,
    pub alignment: Option<i32>,
    pub italic: bool,
    pub underline: bool,
}

fn parse_leading_u32(s: &str) -> Option<u32> {
    let end = s.bytes().take_while(u8::is_ascii_digit).count();
    if end == 0 {
        return None;
    }
    s[..end].parse::<u32>().ok()
}

fn apply_override_block(
    block: &str,
    base_italic: bool,
    base_underline: bool,
    italic: &mut bool,
    underline: &mut bool,
    drawing: &mut bool,
    align: &mut i32,
) {
    let bytes = block.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            i += 1;
            continue;
        }
        i += 1;
        let tag_start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        if i == tag_start {
            continue;
        }
        let tag = &block[tag_start..i];
        let arg_start = i;
        while i < bytes.len() && bytes[i] != b'\\' {
            i += 1;
        }
        let arg = &block[arg_start..i];

        match tag {
            "i" => {
                if let Some(&first) = arg.as_bytes().first()
                    && first.is_ascii_digit()
                {
                    *italic = first != b'0';
                }
            }
            "u" => {
                if let Some(&first) = arg.as_bytes().first()
                    && first.is_ascii_digit()
                {
                    *underline = first != b'0';
                }
            }
            "r" => {
                *italic = base_italic;
                *underline = base_underline;
            }
            "p" => {
                if let Some(level) = parse_leading_u32(arg) {
                    *drawing = level > 0;
                }
            }
            "an" => {
                if let Some(&first) = arg.as_bytes().first()
                    && (b'1'..=b'9').contains(&first)
                {
                    *align = i32::from(first - b'0');
                }
            }
            "a" => {
                if let Some(code) = parse_leading_u32(arg) {
                    let mapped = match code {
                        1 => Some(1),
                        2 => Some(2),
                        3 => Some(3),
                        5 => Some(7),
                        6 => Some(8),
                        7 => Some(9),
                        9 => Some(4),
                        10 => Some(5),
                        11 => Some(6),
                        _ => None,
                    };
                    if let Some(next_align) = mapped {
                        *align = next_align;
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn parse(input: &str, style: Option<&StyleInfo>) -> (Vec<Vec<Cell>>, i32) {
    let base_italic = style.is_some_and(|s| s.italic);
    let base_underline = style.is_some_and(|s| s.underline);
    let mut italic = base_italic;
    let mut underline = base_underline;
    let mut drawing = false;
    let mut align = style.and_then(|s| s.alignment).unwrap_or(2);

    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let mut row: Vec<Cell> = Vec::new();

    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'{'
            && let Some(rel_close) = input[i..].find('}')
        {
            let close = i + rel_close;
            apply_override_block(
                &input[i + 1..close],
                base_italic,
                base_underline,
                &mut italic,
                &mut underline,
                &mut drawing,
                &mut align,
            );
            i = close + 1;
            continue;
        }
        if b == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'N' => {
                    rows.push(row);
                    row = Vec::new();
                    i += 2;
                    continue;
                }
                b'n' | b'h' => {
                    if !drawing {
                        row.push(Cell {
                            ch: ' ',
                            italic,
                            underline,
                        });
                    }
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        let ch = input[i..].chars().next().unwrap();
        if !drawing {
            row.push(Cell {
                ch,
                italic,
                underline,
            });
        }
        i += ch.len_utf8();
    }
    rows.push(row);
    (rows, align)
}

fn trimmed(cells: &[Cell]) -> Vec<Cell> {
    let start = cells
        .iter()
        .position(|c| c.ch != ' ')
        .unwrap_or(cells.len());
    let end = cells
        .iter()
        .rposition(|c| c.ch != ' ')
        .map_or(start, |idx| idx + 1);
    cells[start..end].to_vec()
}

pub fn wrap(rows: Vec<Vec<Cell>>) -> Vec<Vec<Cell>> {
    let mut out = Vec::new();
    for source in rows {
        let mut row = trimmed(&source);
        while row.len() > ROW_CHARS {
            let mut cut = ROW_CHARS;
            while cut > 0 && row[cut].ch != ' ' {
                cut -= 1;
            }
            if cut == 0 {
                cut = ROW_CHARS;
            }
            out.push(trimmed(&row[..cut]));
            row = trimmed(&row[cut..]);
        }
        if !row.is_empty() {
            out.push(row);
        }
    }
    out
}

pub fn encode(ch: char) -> Option<Vec<u8>> {
    if ch == '$' {
        return Some(vec![164]);
    }
    let cp = ch as u32;
    if (32..127).contains(&cp) {
        return Some(vec![cp as u8]);
    }
    charset::teletext(cp).map(<[u8]>::to_vec)
}

pub fn cp850(input: &str, size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(size);
    for ch in input.chars() {
        if out.len() >= size {
            break;
        }
        let cp = ch as u32;
        let byte = if cp < 128 {
            cp as u8
        } else {
            charset::cp850(cp).unwrap_or(b'?')
        };
        out.push(byte);
    }
    out.resize(size, b' ');
    out
}
