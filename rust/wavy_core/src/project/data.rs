//! The data files an expression reads (expressions.cpp's "data files"): a
//! .json, .csv or .tsv in the Project panel, read by its name. A file is read
//! once and kept; it is looked at again twice a second at most, so one saved in
//! another program is read afresh, while a frame asking for it a thousand times
//! costs a lookup each.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime};

use super::text::Wtf8;
use super::value::{Json, Object};
use crate::eval;
use crate::json;

/// A data file as read.
pub struct DataFile {
    /// The file as it is written: sourceText.
    pub text: String,
    /// sourceData: a JSON file's value; a table's rows, each a record by its header.
    pub root: Json,
    /// A table's rows below its header, cell by cell.
    pub cells: Vec<Vec<Json>>,
    /// A table's columns, as its header has them.
    pub columns: usize,
    pub table: bool,
    /// Why it cannot be read; empty when it can.
    pub error: String,
}

struct Kept {
    size: i64,
    modified: Option<SystemTime>,
    data: Arc<DataFile>,
    checked: Instant,
}

fn kept() -> &'static Mutex<HashMap<String, Kept>> {
    static KEPT: OnceLock<Mutex<HashMap<String, Kept>>> = OnceLock::new();
    KEPT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Forgets every file read, so the next asking reads it afresh.
pub fn forget() {
    if let Ok(mut k) = kept().lock() {
        k.clear();
    }
}

/// Windows-1252's 0x80 to 0x9F; the rest of a byte stands for itself.
const HIGH: [u32; 32] = [
    0x20AC, 0x81, 0x201A, 0x192, 0x201E, 0x2026, 0x2020, 0x2021, 0x2C6, 0x2030, 0x160, 0x2039, 0x152, 0x8D, 0x17D, 0x8F, 0x90, 0x2018, 0x2019,
    0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x2DC, 0x2122, 0x161, 0x203A, 0x153, 0x9D, 0x17E, 0x178,
];

/// A text file's characters: UTF-8, with its byte-order mark or without;
/// UTF-16, as spreadsheets save "Unicode text"; the system's own code page for
/// what is no UTF-8.
fn file_text(bytes: &[u8]) -> String {
    let wide = |little: bool| {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|p| if little { u16::from_le_bytes([p[0], p[1]]) } else { u16::from_be_bytes([p[0], p[1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return wide(true);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return wide(false);
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(body) {
        Ok(t) => t.to_string(),
        Err(_) => body
            .iter()
            .map(|&b| {
                let code = if (0x80..0xA0).contains(&b) { HIGH[usize::from(b - 0x80)] } else { u32::from(b) };
                char::from_u32(code).unwrap_or('\u{FFFD}')
            })
            .collect(),
    }
}

/// A table's cell as it was written, and whether it was in quotes.
#[derive(Clone, Default)]
struct Cell {
    text: String,
    quoted: bool,
}

/// A table's rows as spreadsheets write them: a cell in quotes may hold the
/// separator, line breaks and "" for a quote. A line with nothing on it is no row.
fn rows_of(text: &str, separator: char) -> Vec<Vec<Cell>> {
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let mut row: Vec<Cell> = Vec::new();
    let mut cell = Cell::default();
    let mut in_quotes = false;
    fn end_row(rows: &mut Vec<Vec<Cell>>, row: &mut Vec<Cell>, cell: &mut Cell) {
        row.push(std::mem::take(cell));
        if !row.iter().all(|one| !one.quoted && one.text.trim().is_empty()) {
            rows.push(std::mem::take(row));
        }
        row.clear();
    }
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch != '"' {
                cell.text.push(ch);
            } else if chars.peek() == Some(&'"') {
                cell.text.push(ch);
                chars.next();
            } else {
                in_quotes = false;
            }
        } else if ch == '"' && !cell.quoted && cell.text.trim().is_empty() {
            cell.text.clear();
            cell.quoted = true;
            in_quotes = true;
        } else if ch == separator {
            row.push(std::mem::take(&mut cell));
        } else if ch == '\r' || ch == '\n' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            end_row(&mut rows, &mut row, &mut cell);
        } else {
            cell.text.push(ch);
        }
    }
    if !cell.text.is_empty() || cell.quoted || !row.is_empty() {
        end_row(&mut rows, &mut row, &mut cell);
    }
    rows
}

/// A .tsv is split at tabs. A .csv at commas -- or at what its first line
/// holds more of: semicolons, where commas are decimal points, or tabs.
fn separator_of(text: &str, tabs: bool) -> char {
    if tabs {
        return '\t';
    }
    let (mut commas, mut semicolons, mut tabs_seen) = (0, 0, 0);
    let mut quoted = false;
    for ch in text.chars() {
        if ch == '\n' {
            break;
        }
        if ch == '"' {
            quoted = !quoted;
        } else if quoted {
            continue;
        } else if ch == ',' {
            commas += 1;
        } else if ch == ';' {
            semicolons += 1;
        } else if ch == '\t' {
            tabs_seen += 1;
        }
    }
    if semicolons > commas && semicolons >= tabs_seen {
        ';'
    } else if tabs_seen > commas {
        '\t'
    } else {
        ','
    }
}

/// A cell as a value: a number when the whole of it reads as one (with a
/// decimal comma in a table split at semicolons), its text otherwise.
fn cell_value(cell: &Cell, separator: char) -> Json {
    let trimmed = cell.text.trim();
    let read = |t: &str| -> Option<f64> { t.parse::<f64>().ok().filter(|v| v.is_finite()) };
    let mut number = read(trimmed);
    if number.is_none() && separator == ';' && trimmed.matches(',').count() == 1 && !trimmed.contains('.') {
        number = read(&trimmed.replace(',', "."));
    }
    match number {
        Some(v) => Json::Double(v),
        None => Json::String(Wtf8::from(if cell.quoted { cell.text.as_str() } else { trimmed })),
    }
}

fn read_data(suffix: &str, bytes: &[u8]) -> DataFile {
    let text = file_text(bytes);
    let mut made = DataFile { text, root: Json::Null, cells: Vec::new(), columns: 0, table: false, error: String::new() };
    if suffix == "json" {
        let doc = json::parse(made.text.as_bytes());
        let (code, offset) = doc.error();
        if code != json::NO_ERROR {
            let why = match code {
                json::UNTERMINATED_OBJECT => "unterminated object",
                json::MISSING_NAME_SEPARATOR => "missing name separator",
                json::UNTERMINATED_ARRAY => "unterminated array",
                json::MISSING_VALUE_SEPARATOR => "missing value separator",
                json::ILLEGAL_VALUE => "illegal value",
                json::TERMINATION_BY_NUMBER => "invalid termination by number",
                json::ILLEGAL_NUMBER => "illegal number",
                json::ILLEGAL_ESCAPE_SEQUENCE => "invalid escape sequence",
                json::UNTERMINATED_STRING => "unterminated string",
                json::MISSING_OBJECT => "object is missing after a comma",
                json::DEEP_NESTING => "too deeply nested document",
                json::DOCUMENT_TOO_LARGE => "too large document",
                json::GARBAGE_AT_END => "garbage at the end of the document",
                _ => "invalid UTF8 string",
            };
            let end = (offset.max(0) as usize).min(made.text.len());
            let line = made.text.as_bytes()[..end].iter().filter(|&&b| b == b'\n').count() + 1;
            made.error = format!("it is no JSON that can be read ({why}, line {line})");
            return made;
        }
        made.root = Json::read(&doc, doc.root());
        return made;
    }
    made.table = true;
    let separator = separator_of(&made.text, suffix == "tsv");
    let rows = rows_of(&made.text, separator);
    if rows.is_empty() {
        made.error = "the table is empty".to_string();
        return made;
    }
    let mut header: Vec<String> = Vec::new();
    for name in &rows[0] {
        let trimmed = name.text.trim();
        header.push(if trimmed.is_empty() { format!("Column {}", header.len() + 1) } else { trimmed.to_string() });
    }
    made.columns = header.len();
    let mut records = Vec::new();
    for r in rows.iter().skip(1) {
        let mut line: Vec<Json> = r.iter().map(|one| cell_value(one, separator)).collect();
        // A row cut short is filled out with empty cells, as long as the header.
        while line.len() < header.len() {
            line.push(Json::String(Wtf8::new()));
        }
        let mut record = Object::new();
        for (name, value) in header.iter().zip(&line) {
            record.insert(name, value.clone());
        }
        records.push(Json::Object(record));
        made.cells.push(line);
    }
    made.root = Json::Array(records);
    made
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// A data file as it is now, or why it cannot be read.
pub fn data_file(path: &str) -> Result<Arc<DataFile>, String> {
    let suffix = file_name(path).rsplit_once('.').map(|(_, s)| s.to_lowercase()).unwrap_or_default();
    if !matches!(suffix.as_str(), "json" | "csv" | "tsv") {
        let what = if path.is_empty() { "that item" } else { file_name(path) };
        return Err(format!("{what} is no data file: footage() reads .json, .csv and .tsv files"));
    }
    let data = {
        let mut kept = kept().lock().map_err(|_| "the file cannot be read".to_string())?;
        match kept.get(path) {
            Some(k) if k.checked.elapsed().as_millis() < 500 => k.data.clone(),
            _ => {
                let meta = std::fs::metadata(path).ok().filter(|m| m.is_file());
                let size = meta.as_ref().map_or(-1, |m| m.len() as i64);
                let modified = meta.as_ref().and_then(|m| m.modified().ok());
                match kept.get_mut(path) {
                    Some(k) if k.size == size && k.modified == modified => {
                        k.checked = Instant::now();
                        k.data.clone()
                    }
                    _ => {
                        let limit = 64 * 1024 * 1024;
                        let read = (size >= 0 && size <= limit).then(|| std::fs::read(path).ok()).flatten();
                        let made = Arc::new(match read {
                            Some(bytes) => read_data(&suffix, &bytes),
                            None => DataFile {
                                text: String::new(),
                                root: Json::Null,
                                cells: Vec::new(),
                                columns: 0,
                                table: false,
                                error: if size < 0 {
                                    "the file is not there"
                                } else if size > limit {
                                    "the file is larger than 64 MB"
                                } else {
                                    "the file cannot be read"
                                }
                                .to_string(),
                            },
                        });
                        // A handful of files at once.
                        if kept.len() >= 64 && !kept.contains_key(path) {
                            if let Some(first) = kept.keys().next().cloned() {
                                kept.remove(&first);
                            }
                        }
                        kept.insert(path.to_string(), Kept { size, modified, data: made.clone(), checked: Instant::now() });
                        made
                    }
                }
            }
        }
    };
    if !data.error.is_empty() {
        return Err(format!("{}: {}", file_name(path), data.error));
    }
    Ok(data)
}

/// What the Project panel says a data file holds, or why it cannot be read.
pub fn summary(path: &str) -> String {
    let file = match data_file(path) {
        Ok(f) => f,
        Err(why) => return why,
    };
    let counted = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    if file.table {
        return format!("{}, {}", counted(file.cells.len(), "row", "rows"), counted(file.columns, "column", "columns"));
    }
    match &file.root {
        Json::Array(a) => counted(a.len(), "item", "items"),
        Json::Object(o) => counted(o.len(), "member", "members"),
        _ => counted(0, "member", "members"),
    }
}

/// A value of a data file as the program holds values: a number (true 1, false
/// 0), text, an array of up to four numbers. A list or a record stays a place
/// in the file (`at`), to be asked further.
pub fn value_of(at: &eval::Value, v: &Json) -> eval::Value {
    match v {
        Json::Integer(_) | Json::Double(_) => eval::Value::number(v.to_double(0.0)),
        Json::Bool(b) => eval::Value::number(if *b { 1.0 } else { 0.0 }),
        Json::String(s) => eval::Value::text_of(&s.utf16()),
        Json::Array(list) => {
            let numbers = !list.is_empty() && list.len() <= 4 && list.iter().all(|p| matches!(p, Json::Integer(_) | Json::Double(_)));
            if numbers {
                eval::Value::array(&list.iter().map(|p| p.to_double(0.0)).collect::<Vec<_>>())
            } else {
                at.clone()
            }
        }
        Json::Object(_) => at.clone(),
        Json::Null => eval::Value::default(),
    }
}

/// A list or a record joined into text as JavaScript joins one: a list's items
/// by commas, a record as "[object Object]".
pub fn json_text(v: &Json, whole: bool) -> String {
    match v {
        Json::Integer(_) | Json::Double(_) => eval::number_text(v.to_double(0.0)),
        Json::Bool(b) => b.to_string(),
        Json::String(s) => s.to_str().into_owned(),
        Json::Array(list) => list.iter().map(|p| json_text(p, false)).collect::<Vec<_>>().join(","),
        Json::Object(_) => "[object Object]".to_string(),
        Json::Null => if whole { "null".to_string() } else { String::new() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_read_by_its_header_and_its_separator() {
        let t = read_data("csv", b"Team;Score;\nAnjim;1,5;x\n\n\"A;B\"\n");
        assert!(t.error.is_empty());
        assert_eq!((t.columns, t.cells.len()), (3, 2));
        assert_eq!(t.cells[0][1], Json::Double(1.5));
        assert_eq!(t.cells[1], vec![Json::String(Wtf8::from("A;B")), Json::String(Wtf8::new()), Json::String(Wtf8::new())]);
        let first = t.root.as_array().unwrap()[0].as_object().unwrap().clone();
        assert_eq!(first.text("Team"), Wtf8::from("Anjim"));
        assert_eq!(first.text("Column 3"), Wtf8::from("x"));
    }

    #[test]
    fn json_and_its_mistakes() {
        let j = read_data("json", "\u{feff}{\"a\":[1,2],\"b\":null}".as_bytes());
        assert!(j.error.is_empty(), "{}", j.error);
        assert_eq!(json_text(&j.root, true), "[object Object]");
        assert!(read_data("json", b"{\n\"a\": }").error.contains("line 2"));
        assert_eq!(read_data("tsv", b"").error, "the table is empty");
    }
}
