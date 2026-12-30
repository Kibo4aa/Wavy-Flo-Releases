//! A text styled letter by letter, as the Qt program keeps one: the HTML a
//! QTextDocument writes (toHtml) -- a body's style, paragraphs, spans each
//! with its own face, size, weight, slant and colour -- read back into
//! paragraphs of runs over the text's own letters.

use wavy_core::project::{Color, Wtf8};

/// How a run of letters looks, where it says: what it leaves unsaid is the
/// layer's own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub family: Option<String>,
    /// In pixels.
    pub size: Option<f64>,
    pub weight: Option<u16>,
    pub italic: Option<bool>,
    pub color: Option<[f32; 4]>,
    /// As a layer's capitals: 0 as typed, 1 all capitals, 2 small capitals,
    /// 3 all lowercase.
    pub capitals: Option<u8>,
}

impl Style {
    /// This style with `over`'s settings laid over it.
    fn with(&self, over: &Style) -> Style {
        Style {
            family: over.family.clone().or_else(|| self.family.clone()),
            size: over.size.or(self.size),
            weight: over.weight.or(self.weight),
            italic: over.italic.or(self.italic),
            color: over.color.or(self.color),
            capitals: over.capitals.or(self.capitals),
        }
    }
}

/// A paragraph: its runs, each its letters and how they look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paragraph {
    pub runs: Vec<(String, Style)>,
}

impl Paragraph {
    pub fn text(&self) -> String {
        self.runs.iter().map(|(t, _)| t.as_str()).collect()
    }
}

/// A `style` attribute's settings this reads: font-family, font-size,
/// font-weight, font-style, color, and the case (text-transform, or
/// small-caps), as Qt writes them.
fn style_of(declarations: &str) -> Style {
    let mut s = Style::default();
    for part in declarations.split(';') {
        let Some((key, value)) = part.split_once(':') else { continue };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        match key.as_str() {
            "font-family" => {
                let first = value.split(',').next().unwrap_or("").trim().trim_matches(|c| c == '\'' || c == '"').trim();
                if !first.is_empty() {
                    s.family = Some(first.to_string());
                }
            }
            "font-size" => {
                let number: String = value.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                if let Ok(v) = number.parse::<f64>() {
                    if v > 0.0 {
                        // Points as Qt writes a pixel size out (at 96 dots an
                        // inch): an 80-pixel letter is "60pt".
                        let unit = value[number.len()..].trim().to_ascii_lowercase();
                        s.size = Some(if unit.starts_with("px") { v } else { v * 96.0 / 72.0 });
                    }
                }
            }
            "font-weight" => {
                s.weight = match value {
                    "bold" => Some(700),
                    "normal" => Some(400),
                    v => v.parse::<u16>().ok(),
                };
            }
            "font-style" => s.italic = Some(value == "italic" || value == "oblique"),
            "color" => s.color = colour_of(value),
            "text-transform" => {
                s.capitals = Some(match value {
                    "uppercase" => 1,
                    "lowercase" => 3,
                    _ => 0,
                })
            }
            "font-variant" if value == "small-caps" => s.capitals = Some(2),
            _ => {}
        }
    }
    s
}

/// A colour as Qt's HTML writes one: a name (#rrggbb), rgba(r,g,b,alpha)
/// with alpha a fraction, or transparent.
fn colour_of(value: &str) -> Option<[f32; 4]> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("transparent") {
        return Some([0.0; 4]);
    }
    if let Some(inside) = value.strip_prefix("rgba(").and_then(|v| v.strip_suffix(')')) {
        let parts: Vec<f32> = inside.split(',').filter_map(|p| p.trim().parse().ok()).collect();
        if let [r, g, b, a] = parts[..] {
            return Some([r / 255.0, g / 255.0, b / 255.0, a.clamp(0.0, 1.0)]);
        }
        return None;
    }
    let c = Color::from_name(&Wtf8::from(value).utf16());
    c.valid.then(|| c.rgba_f())
}

/// colorValue: a colour as Qt's HTML writes it.
fn colour_text(c: [f32; 4]) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (r, g, b, a) = (byte(c[0]), byte(c[1]), byte(c[2]), byte(c[3]));
    match a {
        255 => format!("#{r:02x}{g:02x}{b:02x}"),
        0 => "transparent".into(),
        _ => {
            let alpha = format!("{:.6}", f64::from(a) / 255.0);
            let alpha = alpha.trim_end_matches('0').trim_end_matches('.');
            format!("rgba({r},{g},{b},{alpha})")
        }
    }
}

/// An attribute's value in a tag's text (`name="..."` or `name='...'`).
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(name) {
        let at = from + at;
        let before = lower[..at].chars().last();
        let rest = lower[at + name.len()..].trim_start();
        if before.is_some_and(char::is_whitespace) && rest.starts_with('=') {
            let after_eq = &tag[tag.len() - rest.len() + 1..];
            let after_eq = after_eq.trim_start();
            let quote = after_eq.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &after_eq[1..];
                return body.find(quote).map(|end| &body[..end]);
            }
            return after_eq.split_whitespace().next();
        }
        from = at + name.len();
    }
    None
}

/// HTML's entities in text: &amp; &lt; &gt; &quot; &apos; &#39; &nbsp; and
/// numbered ones.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        match tail.find(';').filter(|&end| end <= 10) {
            Some(end) => {
                let name = &tail[1..end];
                let ch = match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{00A0}'),
                    n if n.starts_with("#x") || n.starts_with("#X") => u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32),
                    n if n.starts_with('#') => n[1..].parse::<u32>().ok().and_then(char::from_u32),
                    _ => None,
                };
                match ch {
                    Some(c) => {
                        out.push(c);
                        rest = &tail[end + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = &tail[1..];
                    }
                }
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A QTextDocument's HTML as paragraphs of runs (a line break inside a
/// paragraph starts another, as the text's own lines do). None when it is
/// not one.
pub fn paragraphs(html: &str) -> Option<Vec<Paragraph>> {
    let mut out: Vec<Paragraph> = Vec::new();
    let mut base = Style::default();
    let mut stack: Vec<Style> = Vec::new();
    let mut in_paragraph = false;
    // An empty paragraph Qt writes as one with a line break in it.
    let mut empty = false;
    let mut skipping = 0usize;
    let mut rest = html;
    let push_text = |out: &mut Vec<Paragraph>, text: &str, style: &Style| {
        if text.is_empty() {
            return;
        }
        if out.is_empty() {
            out.push(Paragraph::default());
        }
        let p = out.last_mut().expect("a paragraph");
        match p.runs.last_mut() {
            Some((t, s)) if s == style => t.push_str(text),
            _ => p.runs.push((text.to_string(), style.clone())),
        }
    };
    while !rest.is_empty() {
        match rest.find('<') {
            Some(0) => {
                let end = rest.find('>')?;
                let tag = &rest[1..end];
                rest = &rest[end + 1..];
                let closing = tag.starts_with('/');
                let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
                match (name.as_str(), closing) {
                    ("head" | "style" | "title" | "script", false) => skipping += 1,
                    ("head" | "style" | "title" | "script", true) => skipping = skipping.saturating_sub(1),
                    ("body", false) => {
                        base = base.with(&style_of(attribute(tag, "style").unwrap_or("")));
                    }
                    ("p", false) => {
                        out.push(Paragraph::default());
                        in_paragraph = true;
                        let declared = attribute(tag, "style").unwrap_or("");
                        empty = declared.replace(' ', "").contains("-qt-paragraph-type:empty");
                        stack.clear();
                        stack.push(base.with(&style_of(declared)));
                    }
                    ("p", true) => {
                        in_paragraph = false;
                        stack.clear();
                    }
                    ("span", false) => {
                        let now = stack.last().cloned().unwrap_or_else(|| base.clone());
                        stack.push(now.with(&style_of(attribute(tag, "style").unwrap_or(""))));
                    }
                    ("span", true) => {
                        if stack.len() > 1 {
                            stack.pop();
                        }
                    }
                    ("br", _) => {
                        if in_paragraph && !empty {
                            out.push(Paragraph::default());
                        }
                    }
                    _ => {}
                }
            }
            found => {
                let end = found.unwrap_or(rest.len());
                let text = &rest[..end];
                rest = &rest[end..];
                if skipping == 0 && in_paragraph {
                    let style = stack.last().cloned().unwrap_or_else(|| base.clone());
                    push_text(&mut out, &decode(text), &style);
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// One of a run's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Family,
    Size,
    Weight,
    Italic,
    Color,
    Capitals,
}

impl Style {
    /// `setting` left to the layer.
    pub fn forget(&mut self, setting: Setting) {
        match setting {
            Setting::Family => self.family = None,
            Setting::Size => self.size = None,
            Setting::Weight => self.weight = None,
            Setting::Italic => self.italic = None,
            Setting::Color => self.color = None,
            Setting::Capitals => self.capitals = None,
        }
    }
}

/// How a text layer's letters look where nothing else is said: its face,
/// pixel size, weight and slant (its named style's, else Bold or Regular)
/// and colour -- what textDocument gives the document.
pub fn layer_style(l: &wavy_core::project::Layer) -> Style {
    let (weight, italic) = crate::text::style_of(&l.font_style.to_str()).unwrap_or((if l.bold { 700 } else { 400 }, false));
    Style {
        family: Some(l.font.to_string()),
        size: Some(f64::from(crate::raster::qround(l.font_size).max(1))),
        weight: Some(weight),
        italic: Some(italic),
        color: Some(l.color.rgba_f()),
        capitals: None,
    }
}

/// A text layer's own `settings` changed: every letter takes them, as the Qt
/// program merges a setting made for the layer into the whole text.
pub fn whole_changed(l: &mut wavy_core::project::Layer, settings: &[Setting]) {
    use wavy_core::project::Wtf8;
    let styled = if l.rich_html.is_empty() { None } else { paragraphs(&l.rich_html.to_str()).filter(|p| plain(p) == l.text.to_str()) };
    let Some(before) = styled else { return };
    let mut now = letters(&before);
    for (_, style) in &mut now {
        for &setting in settings {
            style.forget(setting);
        }
    }
    let after = from_letters(&now);
    l.text = Wtf8::from(plain(&after).as_str());
    l.rich_html = Wtf8::from(html(&after, &layer_style(l)).as_str());
}

/// A text layer's words all replaced, as the Controls Board and an
/// instance's own words replace them: a styled text's take the look of the
/// first letter they replace; a plain text stays plain.
pub fn replace_words(l: &mut wavy_core::project::Layer, text: &str) {
    use wavy_core::project::Wtf8;
    let styled = if l.rich_html.is_empty() { None } else { paragraphs(&l.rich_html.to_str()).filter(|p| plain(p) == l.text.to_str()) };
    match styled {
        Some(before) => {
            let look = letters(&before).into_iter().find(|(c, _)| *c != '\n').map(|(_, s)| s).unwrap_or_default();
            let now: Vec<(char, Style)> = text.chars().map(|c| (c, look.clone())).collect();
            let after = from_letters(&now);
            l.text = Wtf8::from(plain(&after).as_str());
            l.rich_html = Wtf8::from(html(&after, &layer_style(l)).as_str());
        }
        None => {
            l.text = Wtf8::from(text);
            l.rich_html = Wtf8::new();
        }
    }
}

/// The paragraphs' letters, a line apart: the layer's text.
pub fn plain(paragraphs: &[Paragraph]) -> String {
    paragraphs.iter().map(Paragraph::text).collect::<Vec<_>>().join("\n")
}

/// The letters one by one with their styles, a line break between the
/// paragraphs (styled as the letter before it).
pub fn letters(paragraphs: &[Paragraph]) -> Vec<(char, Style)> {
    let mut out: Vec<(char, Style)> = Vec::new();
    for (k, p) in paragraphs.iter().enumerate() {
        if k > 0 {
            let before = out.last().map(|(_, s)| s.clone()).unwrap_or_default();
            out.push(('\n', before));
        }
        for (text, style) in &p.runs {
            out.extend(text.chars().map(|c| (c, style.clone())));
        }
    }
    out
}

/// Letters back into paragraphs of runs, the letters of a style together.
pub fn from_letters(letters: &[(char, Style)]) -> Vec<Paragraph> {
    let mut out = vec![Paragraph::default()];
    for (c, style) in letters {
        if *c == '\n' {
            out.push(Paragraph::default());
            continue;
        }
        let p = out.last_mut().expect("a paragraph");
        match p.runs.last_mut() {
            Some((t, s)) if s == style => t.push(*c),
            _ => p.runs.push((c.to_string(), style.clone())),
        }
    }
    out
}

/// The letters of `text`, those it keeps of `before` -- its start and its
/// end, as far as they are the same -- styled as they were, and those typed
/// in their place styled as the letter before them (the first, as the
/// letter after).
pub fn retyped(before: &[(char, Style)], text: &str) -> Vec<(char, Style)> {
    let now: Vec<char> = text.chars().collect();
    let start = before.iter().zip(&now).take_while(|((a, _), b)| a == *b).count();
    let room = before.len().min(now.len()) - start;
    let end = before.iter().rev().zip(now.iter().rev()).take(room).take_while(|((a, _), b)| a == *b).count();
    let typed = before
        .get(..start)
        .and_then(|kept| kept.iter().rev().find(|(c, _)| *c != '\n'))
        .or_else(|| before[start..].iter().find(|(c, _)| *c != '\n'))
        .map(|(_, s)| s.clone())
        .unwrap_or_default();
    let mut out: Vec<(char, Style)> = before[..start].to_vec();
    out.extend(now[start..now.len() - end].iter().map(|&c| (c, typed.clone())));
    out.extend(before[before.len() - end..].iter().cloned());
    out
}

/// The letters from `from` to `to` (as the text counts them, a line break
/// one) changed by `change`.
pub fn restyle(letters: &mut [(char, Style)], from: usize, to: usize, change: &dyn Fn(&mut Style)) {
    let to = to.min(letters.len());
    for (c, style) in letters.iter_mut().take(to).skip(from) {
        if *c != '\n' {
            change(style);
        }
    }
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// A style's settings as a `style` attribute holds them, a pixel size in
/// the points Qt writes it as (96 an inch).
fn declarations(s: &Style) -> String {
    let mut d = String::new();
    if let Some(f) = &s.family {
        d.push_str(&format!(" font-family:'{f}';"));
    }
    if let Some(px) = s.size {
        d.push_str(&format!(" font-size:{}pt;", (px * 72.0 / 96.0 * 1e4).round() / 1e4));
    }
    if let Some(w) = s.weight {
        d.push_str(&format!(" font-weight:{w};"));
    }
    if let Some(italic) = s.italic {
        d.push_str(if italic { " font-style:italic;" } else { " font-style:normal;" });
    }
    if let Some(c) = s.color {
        d.push_str(&format!(" color:{};", colour_text(c)));
    }
    match s.capitals {
        Some(1) => d.push_str(" text-transform:uppercase;"),
        Some(2) => d.push_str(" font-variant:small-caps;"),
        Some(3) => d.push_str(" text-transform:lowercase;"),
        Some(_) => d.push_str(" text-transform:none;"),
        None => {}
    }
    d
}

/// A QTextDocument's HTML for the paragraphs, as Qt's toHtml writes one:
/// the layer's style the body's, and each run's written out in full over
/// it -- what a run leaves unsaid the layer's -- so the Qt program reads it
/// back letter for letter.
pub fn html(paragraphs: &[Paragraph], layer: &Style) -> String {
    let block = "margin-top:0px; margin-bottom:0px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:0px;";
    let mut out = String::from(concat!(
        "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.0//EN\" \"http://www.w3.org/TR/REC-html40/strict.dtd\">\n",
        "<html><head><meta name=\"qrichtext\" content=\"1\" /><meta charset=\"utf-8\" /><style type=\"text/css\">\n",
        "p, li { white-space: pre-wrap; }\n",
        "hr { height: 1px; border-width: 0; }\n",
        "li.unchecked::marker { content: \"\\2610\"; }\n",
        "li.checked::marker { content: \"\\2612\"; }\n",
        "</style></head><body style=\"",
    ));
    let mut body = layer.clone();
    body.color = None;
    out.push_str(&declarations(&body));
    out.push_str("\">");
    for p in paragraphs {
        out.push('\n');
        if p.runs.iter().all(|(t, _)| t.is_empty()) {
            out.push_str(&format!("<p style=\"-qt-paragraph-type:empty; {block}\"><br /></p>"));
            continue;
        }
        out.push_str(&format!("<p style=\" {block}\">"));
        for (text, style) in p.runs.iter().filter(|(t, _)| !t.is_empty()) {
            out.push_str(&format!("<span style=\"{}\">{}</span>", declarations(&layer.with(style)), escaped(text)));
        }
        out.push_str("</p>");
    }
    out.push_str("</body></html>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_qt_document_read_back() {
        let html = r#"<!DOCTYPE HTML PUBLIC "-//W3C//DTD HTML 4.0//EN" "http://www.w3.org/TR/REC-html40/strict.dtd">
<html><head><meta name="qrichtext" content="1" /><meta charset="utf-8" /><style type="text/css">
p, li { white-space: pre-wrap; }
</style></head><body style=" font-family:'Arial'; font-size:80pt; font-weight:700; font-style:normal;">
<table border="0" style="-qt-table-type: root; margin-top:0px;">
<tr>
<td style="border: none;">
<p align="center" style=" margin-top:0px; line-height:120%;"><span style=" font-size:60pt; color:#ff0000;">W</span><span style=" font-size:60pt; color:#ffffff;">avy-Flo &amp; A</span></p>
<p style=" margin-top:0px;">two<br />three</p></td></tr></table></body></html>"#;
        let ps = paragraphs(html).expect("paragraphs");
        let texts: Vec<String> = ps.iter().map(Paragraph::text).collect();
        assert_eq!(texts, vec!["Wavy-Flo & A", "two", "three"]);
        let (w, red) = &ps[0].runs[0];
        assert_eq!(w, "W");
        assert_eq!(red.color, Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(red.size, Some(80.0));
        assert_eq!(red.family.as_deref(), Some("Arial"));
        assert_eq!(red.weight, Some(700));
        assert_eq!(ps[0].runs[1].1.color, Some([1.0, 1.0, 1.0, 1.0]));
        // A paragraph with no span of its own takes the body's.
        assert!((ps[1].runs[0].1.size.unwrap_or(0.0) - 80.0 * 96.0 / 72.0).abs() < 1e-9);
        // An empty paragraph as Qt writes it is one paragraph.
        let empty = r#"<body><p style="-qt-paragraph-type:empty; margin-top:0px;"><br /></p><p>x</p></body>"#;
        assert_eq!(paragraphs(empty).map(|ps| ps.len()), Some(2));
        assert_eq!(colour_of("rgba(255,0,0,0.501961)").map(|c| (c[0], (c[3] * 255.0).round())), Some((1.0, 128.0)));
    }

    /// Written as Qt writes it and read back the same: every run's style in
    /// full over the layer's, an empty paragraph kept, a colour half seen.
    #[test]
    fn written_and_read_back() {
        let layer = Style { family: Some("Arial".into()), size: Some(80.0), weight: Some(700), italic: Some(false), color: Some([1.0, 1.0, 1.0, 1.0]), capitals: None };
        let red = Style { color: Some([1.0, 0.0, 0.0, 1.0]), size: Some(50.0), ..Style::default() };
        let faint = Style { italic: Some(true), color: Some([0.0, 0.0, 1.0, 128.0 / 255.0]), capitals: Some(1), ..Style::default() };
        let written = vec![
            Paragraph { runs: vec![("W".into(), red.clone()), ("avy & <Flo>".into(), Style::default())] },
            Paragraph::default(),
            Paragraph { runs: vec![("two".into(), faint.clone())] },
        ];
        let html = html(&written, &layer);
        let read = paragraphs(&html).expect("paragraphs");
        assert_eq!(read.iter().map(Paragraph::text).collect::<Vec<_>>(), vec!["Wavy & <Flo>", "", "two"]);
        assert_eq!(read[0].runs[0].1, layer.with(&red));
        assert_eq!(read[0].runs[1].1, layer);
        let two = &read[2].runs[0].1;
        assert_eq!((two.italic, two.size, two.weight, two.capitals), (Some(true), Some(80.0), Some(700), Some(1)));
        assert!((two.color.expect("a colour")[3] - 128.0 / 255.0).abs() < 1e-3);
        assert_eq!(plain(&read), "Wavy & <Flo>\n\ntwo");
    }

    /// Typed into, a styled text keeps its letters' styles; a letter typed
    /// takes the one before it, the first the one after; a stretch restyled.
    #[test]
    fn letters_typed_and_restyled() {
        let red = Style { color: Some([1.0, 0.0, 0.0, 1.0]), ..Style::default() };
        let big = Style { size: Some(90.0), ..Style::default() };
        let ps = vec![Paragraph { runs: vec![("ab".into(), red.clone()), ("cd".into(), big.clone())] }, Paragraph { runs: vec![("ef".into(), Style::default())] }];
        let before = letters(&ps);
        assert_eq!(before.len(), 7);
        // "ab|X|cd": X is red, as b is.
        let typed = retyped(&before, "abXcd\nef");
        assert_eq!(from_letters(&typed)[0].runs, vec![("abX".to_string(), red.clone()), ("cd".to_string(), big.clone())]);
        // At the very start: as the letter after.
        let typed = retyped(&before, "Zabcd\nef");
        assert_eq!(from_letters(&typed)[0].runs[0], ("Zab".to_string(), red.clone()));
        // A stretch taken out across the line: what is left keeps its own.
        let cut = retyped(&before, "abf");
        assert_eq!(from_letters(&cut), vec![Paragraph { runs: vec![("ab".into(), red.clone()), ("f".into(), Style::default())] }]);
        // The same letters again: nothing changes.
        assert_eq!(retyped(&before, "abcd\nef"), before);
        // c to e restyled italic: the line break left as it is.
        let mut styled = before.clone();
        restyle(&mut styled, 2, 6, &|s| s.italic = Some(true));
        let back = from_letters(&styled);
        assert_eq!(back[0].runs[1], ("cd".to_string(), Style { italic: Some(true), ..big.clone() }));
        assert_eq!(back[1].runs, vec![("e".to_string(), Style { italic: Some(true), ..Style::default() }), ("f".to_string(), Style::default())]);
    }
}
