//! Synthetic multi-format payloads and structural receivers for the isolated guest.
//! Pure data only: no Win32 calls, no real clipboard access, and no filesystem I/O.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Html,
    Rtf,
    Image,
    File,
}

const MAX_TEXT_BYTES: usize = 64 * 1024;

const HTML_FRAGMENT: &str = "<p><strong>Paste3000 HTML 片段 &amp; marker</strong></p>";
const RTF_SAMPLE: &str =
    "{\\rtf1\\ansi\\ansicpg1252{\\fonttbl{\\f0\\fnil Segoe UI;}}\\pard\\b Paste3000 RTF \\u20013 ?\\u25991 ?\\b0\\par}";
const RTF_MARKER: &str = "\\pard\\b Paste3000 RTF \\u20013 ?\\u25991 ?\\b0\\par";

const DIB_SIZE: usize = 40 + 16;
// Bottom-up 2x2 24-bit BGR rows, each padded from 6 to 8 bytes with zero.
const DIB_PIXELS: [u8; 16] = [
    30, 20, 10, 60, 50, 40, 0, 0, // bottom row
    90, 80, 70, 240, 235, 230, 0, 0, // top row
];

pub(crate) fn payload(format: Format, file: &Path) -> Vec<u8> {
    match format {
        Format::Html => html_payload(),
        Format::Rtf => {
            let mut bytes = RTF_SAMPLE.as_bytes().to_vec();
            bytes.push(0);
            bytes
        }
        Format::Image => dib_payload(),
        Format::File => hdrop_payload(file),
    }
}

pub(crate) fn verify(format: Format, data: &[u8], file: &Path) -> bool {
    match format {
        Format::Html => verify_html(data),
        Format::Rtf => verify_rtf(data),
        Format::Image => verify_dib(data),
        Format::File => verify_hdrop(data, file),
    }
}

fn html_payload() -> Vec<u8> {
    const BEFORE: &[u8] = b"<html><body><!--StartFragment-->";
    const AFTER: &[u8] = b"<!--EndFragment--></body></html>";

    let start_html = html_header(0, 0, 0, 0).len();
    let start_fragment = start_html + BEFORE.len();
    let end_fragment = start_fragment + HTML_FRAGMENT.len();
    let end_html = end_fragment + AFTER.len();

    let mut out = html_header(start_html, end_html, start_fragment, end_fragment).into_bytes();
    out.extend_from_slice(BEFORE);
    out.extend_from_slice(HTML_FRAGMENT.as_bytes());
    out.extend_from_slice(AFTER);
    out.push(0);
    out
}

fn html_header(
    start_html: usize,
    end_html: usize,
    start_fragment: usize,
    end_fragment: usize,
) -> String {
    format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\n\
         StartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
    )
}

fn verify_html(data: &[u8]) -> bool {
    if data.len() < 64 || data.len() > MAX_TEXT_BYTES || data.last() != Some(&0) {
        return false;
    }
    let body = &data[..data.len() - 1];
    if body.contains(&0) {
        return false;
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };

    let mut lines = text.split("\r\n");
    if lines.next() != Some("Version:0.9") {
        return false;
    }
    const KEYS: [&str; 4] = ["StartHTML", "EndHTML", "StartFragment", "EndFragment"];
    let mut header_end = "Version:0.9\r\n".len();
    let mut offsets = [0usize; 4];
    for (i, key) in KEYS.iter().enumerate() {
        let Some(line) = lines.next() else {
            return false;
        };
        let Some((name, value)) = line.split_once(':') else {
            return false;
        };
        if name != *key || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let Ok(parsed) = value.parse::<usize>() else {
            return false;
        };
        offsets[i] = parsed;
        header_end += line.len() + 2;
    }
    let [start_html, end_html, start_fragment, end_fragment] = offsets;

    if start_html < header_end || start_html > end_html || end_html > body.len() {
        return false;
    }
    if start_fragment < start_html || start_fragment > end_fragment || end_fragment > end_html {
        return false;
    }
    // str::get enforces char boundaries so malformed offsets fail instead of panicking.
    if text.get(start_html..start_html + 5) != Some("<html") {
        return false;
    }
    text.get(start_fragment..end_fragment) == Some(HTML_FRAGMENT)
}

fn verify_rtf(data: &[u8]) -> bool {
    if data.len() < 16 || data.len() > MAX_TEXT_BYTES || data.last() != Some(&0) {
        return false;
    }
    let body = &data[..data.len() - 1];
    if body.contains(&0) || !body.starts_with(b"{\\rtf1") || !body.ends_with(b"}") {
        return false;
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };
    if !text.contains(RTF_MARKER) {
        return false;
    }

    let mut depth = 0usize;
    let mut iter = body.iter().copied();
    while let Some(byte) = iter.next() {
        if byte == b'\\' {
            if iter.next().is_none() {
                return false;
            }
            continue;
        }
        match byte {
            b'{' => depth += 1,
            b'}' => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    depth == 0
}

fn put_u16(out: &mut [u8], offset: usize, value: u16) {
    out[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(out: &mut [u8], offset: usize, value: u32) {
    out[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_i32(out: &mut [u8], offset: usize, value: i32) {
    out[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn get_u16(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

fn get_u32(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn get_i32(data: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn dib_payload() -> Vec<u8> {
    let mut out = vec![0u8; DIB_SIZE];
    put_u32(&mut out, 0, 40); // biSize = BITMAPINFOHEADER
    put_i32(&mut out, 4, 2); // biWidth
    put_i32(&mut out, 8, 2); // biHeight (bottom-up)
    put_u16(&mut out, 12, 1); // biPlanes
    put_u16(&mut out, 14, 24); // biBitCount
    put_u32(&mut out, 16, 0); // BI_RGB
    put_u32(&mut out, 20, 16); // biSizeImage (2 rows * 8 stride)
    put_i32(&mut out, 24, 2835); // biXPelsPerMeter (72 DPI)
    put_i32(&mut out, 28, 2835); // biYPelsPerMeter
    out[40..].copy_from_slice(&DIB_PIXELS);
    out
}

fn verify_dib(data: &[u8]) -> bool {
    data.len() == DIB_SIZE
        && get_u32(data, 0) == 40
        && get_i32(data, 4) == 2
        && get_i32(data, 8) == 2
        && get_u16(data, 12) == 1
        && get_u16(data, 14) == 24
        && get_u32(data, 16) == 0
        && get_u32(data, 20) == 16
        && get_u32(data, 32) == 0 // biClrUsed
        && get_u32(data, 36) == 0 // biClrImportant
        && data[40..] == DIB_PIXELS[..]
}

fn wide_units(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().collect()
}

fn hdrop_payload(file: &Path) -> Vec<u8> {
    if file.as_os_str().is_empty() {
        return Vec::new();
    }
    let units = wide_units(file);
    let mut out = Vec::with_capacity(20 + (units.len() + 2) * 2);
    out.extend_from_slice(&20u32.to_le_bytes()); // pFiles
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    out.extend_from_slice(&0i32.to_le_bytes()); // fNC
    out.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&[0, 0, 0, 0]); // string terminator + list terminator
    out
}

fn verify_hdrop(data: &[u8], file: &Path) -> bool {
    if file.as_os_str().is_empty() || data.len() < 26 || data.len() > 65536 || data.len() % 2 != 0 {
        return false;
    }
    if get_u32(data, 0) != 20
        || get_i32(data, 4) != 0
        || get_i32(data, 8) != 0
        || get_i32(data, 12) != 0
        || get_u32(data, 16) != 1
    {
        return false;
    }

    let units: Vec<u16> = data[20..]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let Some(first_nul) = units.iter().position(|&u| u == 0) else {
        return false;
    };
    if first_nul + 2 != units.len() || units[first_nul + 1] != 0 {
        return false;
    }
    if String::from_utf16(&units[..first_nul]).is_err() {
        return false;
    }
    units[..first_nul] == wide_units(file)[..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path() -> &'static Path {
        Path::new(r"C:\synthetic-guest-temp\中文 目录\样本 文件.txt")
    }

    fn other_path() -> &'static Path {
        Path::new(r"C:\synthetic-guest-temp\中文 目录\样本 文件 2.txt")
    }

    const ALL: [Format; 4] = [Format::Html, Format::Rtf, Format::Image, Format::File];

    #[test]
    fn formatted_targets_can_distinguish_the_plain_fallback() {
        let html = String::from_utf8(payload(Format::Html, path())).unwrap();
        assert!(html.contains("<strong>Paste3000 HTML 片段 &amp; marker</strong>"));
        let rtf = String::from_utf8(payload(Format::Rtf, path())).unwrap();
        assert!(rtf.contains(r"\b Paste3000 RTF"));
    }

    #[test]
    fn fixed_samples_roundtrip_and_non_file_ignores_path() {
        for format in ALL {
            let bytes = payload(format, path());
            assert!(verify(format, &bytes, path()));
            if format != Format::File {
                assert!(verify(format, &bytes, Path::new("")));
                assert!(payload(format, other_path()) == bytes);
            }
        }
        assert!(payload(Format::File, Path::new("")).is_empty());
        assert!(!verify(
            Format::File,
            &payload(Format::File, path()),
            Path::new("")
        ));
    }

    #[test]
    fn all_formats_reject_truncation_and_extra_padding() {
        for format in ALL {
            let bytes = payload(format, path());
            for cut in [0, 1, bytes.len() / 2, bytes.len() - 1] {
                assert!(!verify(format, &bytes[..cut], path()));
            }
            let mut padded = bytes;
            padded.extend_from_slice(&[0; 8]);
            assert!(!verify(format, &padded, path()));
        }
    }

    fn replace_html_offset(text: &str, key: &str, digits: &str) -> String {
        let start = text.find(key).unwrap() + key.len();
        format!("{}{}{}", &text[..start], digits, &text[start + 10..])
    }

    #[test]
    fn html_rejects_offset_and_fragment_tampering() {
        let good = payload(Format::Html, path());
        assert!(good.last() == Some(&0));
        let text = String::from_utf8(good[..good.len() - 1].to_vec()).unwrap();

        for key in ["StartHTML:", "EndHTML:", "StartFragment:", "EndFragment:"] {
            let mutated = format!("{}\0", replace_html_offset(&text, key, "0000000000"));
            assert!(!verify(Format::Html, mutated.as_bytes(), path()));
        }

        let non_digit = replace_html_offset(&text, "StartHTML:", "00000000x0");
        assert!(!verify(
            Format::Html,
            format!("{non_digit}\0").as_bytes(),
            path()
        ));

        let mut bad_fragment = good.clone();
        let pos = bad_fragment
            .windows(7)
            .position(|w| w == b"Paste30")
            .unwrap();
        bad_fragment[pos] = b'X';
        assert!(!verify(Format::Html, &bad_fragment, path()));

        let mut bad_utf8 = good.clone();
        let pos = bad_utf8.windows(2).position(|w| w == b"<p").unwrap() + 1;
        bad_utf8[pos] = 0xff;
        assert!(!verify(Format::Html, &bad_utf8, path()));

        let mut inner_nul = good;
        inner_nul[120] = 0;
        assert!(!verify(Format::Html, &inner_nul, path()));
    }

    #[test]
    fn rtf_rejects_header_brace_and_sample_tampering() {
        let good = payload(Format::Rtf, path());
        assert!(good.starts_with(b"{\\rtf1") && good.ends_with(&[b'}', 0]));

        assert!(!verify(Format::Rtf, &good[..good.len() - 1], path()));

        let mut wrong_version = good.clone();
        wrong_version[5] = b'2';
        assert!(!verify(Format::Rtf, &wrong_version, path()));

        let mut missing_close = good.clone();
        missing_close.remove(good.len() - 2);
        assert!(!verify(Format::Rtf, &missing_close, path()));

        let mut unbalanced = good.clone();
        unbalanced.insert(5, b'{');
        assert!(!verify(Format::Rtf, &unbalanced, path()));

        let mut wrong_text = RTF_SAMPLE
            .replacen("Paste3000", "Paste9000", 1)
            .into_bytes();
        wrong_text.push(0);
        assert!(!verify(Format::Rtf, &wrong_text, path()));
    }

    #[test]
    fn dib_rejects_header_and_pixel_tampering() {
        let good = payload(Format::Image, path());
        assert!(good.len() == DIB_SIZE);

        let cases: [(usize, [u8; 4], usize); 6] = [
            (4, 3u32.to_le_bytes(), 4),   // biWidth
            (8, 3i32.to_le_bytes(), 4),   // biHeight
            (12, 2u32.to_le_bytes(), 2),  // biPlanes
            (14, 32u32.to_le_bytes(), 2), // biBitCount
            (16, 3u32.to_le_bytes(), 4),  // BI_BITFIELDS
            (20, 12u32.to_le_bytes(), 4), // biSizeImage
        ];
        for (offset, bytes, len) in cases {
            let mut bad = good.clone();
            bad[offset..offset + len].copy_from_slice(&bytes[..len]);
            assert!(!verify(Format::Image, &bad, path()));
        }

        for pixel in [40usize, 45, 53, 55] {
            let mut bad = good.clone();
            bad[pixel] ^= 0x40;
            assert!(!verify(Format::Image, &bad, path()));
        }
    }

    #[test]
    fn hdrop_rejects_wrong_path_and_malformed_wide_list() {
        let ascii = Path::new(r"D:\guest temp\plain name.txt");
        let ascii_bytes = payload(Format::File, ascii);
        assert!(verify(Format::File, &ascii_bytes, ascii));

        let good = payload(Format::File, path());
        assert!(!verify(Format::File, &good, other_path()));
        assert!(!verify(
            Format::File,
            &good,
            Path::new(r"C:\synthetic-guest-temp\中文 目录\样本 文件")
        ));
        assert!(!verify(
            Format::File,
            &ascii_bytes,
            Path::new(r"d:\guest temp\plain name.txt")
        ));

        let mut fwide0 = good.clone();
        fwide0[16] = 0;
        assert!(!verify(Format::File, &fwide0, path()));

        let mut pfiles = good.clone();
        pfiles[0] = 21;
        assert!(!verify(Format::File, &pfiles, path()));

        assert!(!verify(Format::File, &good[..good.len() - 2], path()));
        assert!(!verify(Format::File, &good[..good.len() - 3], path()));

        let mut triple_nul = good.clone();
        triple_nul.extend_from_slice(&[0, 0]);
        assert!(!verify(Format::File, &triple_nul, path()));

        let mut early_nul = good.clone();
        early_nul[22] = 0;
        early_nul[23] = 0;
        assert!(!verify(Format::File, &early_nul, path()));
    }
}
