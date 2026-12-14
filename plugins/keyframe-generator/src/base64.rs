const DECODE: [u8; 256] = {
    let mut table = [0xFFu8; 256];
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut i = 0;
    while i < alphabet.len() {
        table[alphabet[i] as usize] = i as u8;
        i += 1;
    }
    table
};

pub fn decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut length = bytes.len();
    while length > 0 && bytes[length - 1] == b'=' {
        length -= 1;
    }

    let mut out = Vec::with_capacity((length * 3) / 4);
    let mut i = 0;
    while i + 3 < length {
        let a = u32::from(DECODE[bytes[i] as usize]);
        let b = u32::from(DECODE[bytes[i + 1] as usize]);
        let c = u32::from(DECODE[bytes[i + 2] as usize]);
        let d = u32::from(DECODE[bytes[i + 3] as usize]);
        let v = (a << 18) | (b << 12) | (c << 6) | d;
        out.push((v >> 16) as u8);
        out.push(((v >> 8) & 0xFF) as u8);
        out.push((v & 0xFF) as u8);
        i += 4;
    }

    let rest = length - i;
    if rest >= 2 {
        let a = u32::from(DECODE[bytes[i] as usize]);
        let b = u32::from(DECODE[bytes[i + 1] as usize]);
        let c = if rest == 3 {
            u32::from(DECODE[bytes[i + 2] as usize])
        } else {
            0
        };
        let v = (a << 18) | (b << 12) | (c << 6);
        out.push((v >> 16) as u8);
        if rest == 3 {
            out.push(((v >> 8) & 0xFF) as u8);
        }
    }

    out
}
