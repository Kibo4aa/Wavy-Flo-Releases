//! The fonts on the system as the font picker lists them (main.cpp's
//! GroupedFontPicker): every family with its faces, grouped by the scripts
//! its own face can set, and each family's row -- its name and a sample of
//! its script, set in it -- drawn ahead in the background, as the Qt list
//! measured its rows ahead while Wavy-Flo was idle.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use cosmic_text::{fontdb, Attrs, Buffer, Color, Family as Named, FontSystem, Metrics, Shaping, SwashCache, Wrap};
use swash::StringId;

/// The groups, each with the sample its rows show. The sample is short and
/// mixed on purpose: kana beside kanji, so a row shows what the font can
/// really set. Latin needs none -- the family's name is set in the font and
/// says the same thing.
pub const GROUPS: [(&str, &str); 8] = [
    ("Japanese \u{B7} \u{65E5}\u{672C}\u{8A9E}", "\u{3042}\u{30A2}\u{65E5}\u{672C}\u{8A9E}"),
    ("Chinese \u{B7} \u{4E2D}\u{6587}", "\u{4E2D}\u{6587}\u{5B57}\u{9AD4}"),
    ("Korean \u{B7} \u{D55C}\u{AD6D}\u{C5B4}", "\u{D55C}\u{AD6D}\u{C5B4} \u{AE00}\u{AF34}"),
    ("Arabic \u{B7} \u{627}\u{644}\u{639}\u{631}\u{628}\u{64A}\u{629}", "\u{646}\u{645}\u{648}\u{630}\u{62C} \u{627}\u{644}\u{62E}\u{637}"),
    ("Indic scripts", "\u{928}\u{92E}\u{942}\u{928}\u{93E} \u{92A}\u{93E}\u{920}"),
    ("Cyrillic", "\u{41F}\u{440}\u{438}\u{43C}\u{435}\u{440} \u{442}\u{435}\u{43A}\u{441}\u{442}\u{430}"),
    ("Latin", ""),
    ("Symbols & Other", "123 \u{B7} \u{25C7} \u{25CB} \u{2726}"),
];

/// A face of a family, by the name its maker gave it.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub name: String,
    pub weight: u16,
    pub italic: bool,
}

/// A family of faces.
#[derive(Clone, Debug)]
pub struct Family {
    /// Its name in English (else its first), as the list shows it.
    pub name: String,
    /// Every name it goes by, in every language.
    pub names: Vec<String>,
    /// Its faces, lightest first, each upright before slanted.
    pub styles: Vec<Style>,
    /// The sample of the first group it is in ("" for Latin).
    pub sample: &'static str,
    /// Whether its own face has Latin letters: its name is set in it then.
    pub latin: bool,
}

/// One of GROUPS and the families in it, by their place in the catalog.
#[derive(Clone, Debug)]
pub struct Group {
    pub title: &'static str,
    pub sample: &'static str,
    pub families: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub families: Vec<Family>,
    pub groups: Vec<Group>,
}

impl Catalog {
    /// The family going by `name` (in any language, any case).
    pub fn find(&self, name: &str) -> Option<usize> {
        let wanted = name.trim().to_lowercase();
        if wanted.is_empty() {
            return None;
        }
        self.families.iter().position(|f| f.names.iter().any(|n| n.to_lowercase() == wanted))
    }

    /// The faces of the family going by `name`.
    pub fn styles(&self, name: &str) -> &[Style] {
        self.find(name).map(|i| self.families[i].styles.as_slice()).unwrap_or(&[])
    }
}

/// The catalog read from a font database.
pub fn read_catalog(db: &fontdb::Database) -> Catalog {
    // The faces of each family, by its first name.
    let mut place: HashMap<String, usize> = HashMap::new();
    let mut faces: Vec<(Family, Vec<fontdb::ID>)> = Vec::new();
    for face in db.faces() {
        let Some((first, _)) = face.families.first() else { continue };
        if first.is_empty() {
            continue;
        }
        let at = *place.entry(first.to_lowercase()).or_insert_with(|| {
            faces.push((Family { name: first.clone(), names: Vec::new(), styles: Vec::new(), sample: "", latin: false }, Vec::new()));
            faces.len() - 1
        });
        let (family, ids) = &mut faces[at];
        for (name, _) in &face.families {
            if !family.names.contains(name) {
                family.names.push(name.clone());
            }
        }
        ids.push(face.id);
    }
    let mut families = Vec::with_capacity(faces.len());
    for (mut family, ids) in faces {
        // The faces of normal width: a narrow or wide one (Arial Narrow,
        // named Arial by its maker) is not what a style name asks for, and
        // a text is set in normal width -- unless the family has no other.
        let normal = ids.iter().any(|&id| db.face(id).is_some_and(|f| f.stretch == fontdb::Stretch::Normal));
        for id in ids {
            let Some(face) = db.face(id) else { continue };
            if normal && face.stretch != fontdb::Stretch::Normal {
                continue;
            }
            let italic = face.style != fontdb::Style::Normal;
            // A variable face comes in its named instances, as DirectWrite
            // (and so Qt) lists them.
            let instances = db.with_face_data(id, |data, index| named_instances(data, index, italic)).unwrap_or_default();
            if !instances.is_empty() {
                for style in instances {
                    if !family.styles.iter().any(|s| s.name.eq_ignore_ascii_case(&style.name)) {
                        family.styles.push(style);
                    }
                }
                continue;
            }
            let name = db
                .with_face_data(id, |data, index| {
                    let font = swash::FontRef::from_index(data, index as usize)?;
                    let strings = font.localized_strings();
                    let found = strings
                        .find_by_id(StringId::TypographicSubFamily, Some("en"))
                        .or_else(|| strings.find_by_id(StringId::SubFamily, Some("en")))
                        .or_else(|| strings.find_by_id(StringId::TypographicSubFamily, None))
                        .or_else(|| strings.find_by_id(StringId::SubFamily, None))?;
                    Some(found.to_string())
                })
                .flatten()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| style_name(face.weight.0, italic));
            let style = Style { name, weight: face.weight.0, italic };
            if !family.styles.iter().any(|s| s.name.eq_ignore_ascii_case(&style.name)) {
                family.styles.push(style);
            }
        }
        family.styles.sort_by_key(|s| (s.weight, s.italic));
        families.push(family);
    }
    families.sort_by_cached_key(|f| f.name.to_lowercase());
    // The groups, by the letters the family's own upright face has: not the
    // faces the system would fall back on, which would put every family in
    // every group.
    let mut groups: Vec<Group> = GROUPS.iter().map(|&(title, sample)| Group { title, sample, families: Vec::new() }).collect();
    for (i, family) in families.iter_mut().enumerate() {
        let families_asked = [fontdb::Family::Name(&family.name)];
        let query = fontdb::Query { families: &families_asked, weight: fontdb::Weight::NORMAL, stretch: fontdb::Stretch::Normal, style: fontdb::Style::Normal };
        let has = db
            .query(&query)
            .and_then(|id| {
                db.with_face_data(id, |data, index| {
                    let font = swash::FontRef::from_index(data, index as usize)?;
                    let map = font.charmap();
                    let probe = ['\u{3042}', '\u{30A2}', '\u{D55C}', '\u{4E2D}', '\u{627}', '\u{5D0}', '\u{905}', '\u{985}', '\u{410}', 'A'];
                    Some(probe.map(|c| map.map(c) != 0))
                })
                .flatten()
            })
            .unwrap_or([false; 10]);
        let [hiragana, katakana, hangul, han, arabic, hebrew, devanagari, bengali, cyrillic, latin] = has;
        family.latin = latin;
        let mut put = |g: usize| {
            groups[g].families.push(i);
            if family.sample.is_empty() {
                family.sample = GROUPS[g].1;
            }
        };
        // Which scripts it can set, not which it is for: every Korean font
        // here ships kana as well. A font stands in each group it serves.
        let kana = hiragana || katakana;
        if kana {
            put(0);
        }
        if hangul {
            put(2);
        }
        // Han alone is Chinese; han with both of the others is a pan-CJK
        // font, which sets Chinese too; han with kana only is Japanese kanji.
        if han && kana == hangul {
            put(1);
        }
        if kana || hangul || han {
            continue;
        }
        if arabic || hebrew {
            put(3);
        } else if devanagari || bengali {
            put(4);
        } else if cyrillic {
            put(5);
        } else if latin {
            put(6);
        } else {
            put(7);
        }
    }
    Catalog { families, groups }
}

/// A variable face's named instances at its own width (a condensed one is
/// not what a style name asks for), each at its weight.
fn named_instances(data: &[u8], index: u32, italic: bool) -> Vec<Style> {
    let Some(font) = swash::FontRef::from_index(data, index as usize) else { return Vec::new() };
    let Some(weight) = font.variations().find_by_tag(swash::tag_from_bytes(b"wght")) else { return Vec::new() };
    let width = font.variations().find_by_tag(swash::tag_from_bytes(b"wdth"));
    font.instances()
        .filter_map(|instance| {
            let values: Vec<f32> = instance.values().collect();
            if width.is_some_and(|w| values.get(w.index()).is_some_and(|&v| (v - w.default_value()).abs() > 0.5)) {
                return None;
            }
            let name = instance.name(Some("en")).or_else(|| instance.name(None))?.to_string();
            let weight = values.get(weight.index())?.round().clamp(1.0, 1000.0) as u16;
            (!name.trim().is_empty()).then_some(Style { name, weight, italic })
        })
        .collect()
}

/// A face's name made from its weight, for a font that names none.
fn style_name(weight: u16, italic: bool) -> String {
    let base = match weight {
        0..=149 => "Thin",
        150..=249 => "ExtraLight",
        250..=349 => "Light",
        350..=449 => "Regular",
        450..=549 => "Medium",
        550..=649 => "SemiBold",
        650..=749 => "Bold",
        750..=849 => "ExtraBold",
        _ => "Black",
    };
    match (base, italic) {
        ("Regular", true) => "Italic".to_owned(),
        (b, true) => format!("{b} Italic"),
        (b, false) => b.to_owned(),
    }
}

/// Letters drawn: how much of each pixel they cover, row by row.
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub alpha: Vec<u8>,
}

/// A family's row: its name and its sample, each set in it, drawn at
/// `scale` pixels to the point.
#[derive(Clone, Debug)]
pub struct Row {
    pub scale: f32,
    pub name: Option<Picture>,
    pub sample: Option<Picture>,
}

/// The point size the rows are set at (11 pt on a 96 dpi screen).
pub const ROW_TEXT: f32 = 14.7;

/// `text` set in `family` at `px` pixels.
pub fn draw_text(fonts: &mut FontSystem, cache: &mut SwashCache, family: &str, text: &str, px: f32) -> Option<Picture> {
    if text.is_empty() {
        return None;
    }
    let line = (px * 1.5).ceil();
    let mut buffer = Buffer::new(fonts, Metrics::new(px, line));
    buffer.set_wrap(Wrap::None);
    buffer.set_size(None, None);
    buffer.set_text(text, &Attrs::new().family(Named::Name(family)), Shaping::Advanced, None);
    buffer.shape_until_scroll(fonts, false);
    let width = buffer.layout_runs().map(|r| r.line_w).fold(0.0f32, f32::max).ceil() as usize + 2;
    let height = line as usize;
    if width <= 2 || height == 0 {
        return None;
    }
    let mut alpha = vec![0u8; width * height];
    buffer.draw(fonts, cache, Color::rgb(255, 255, 255), |x, y, w, h, c| {
        for yy in y.max(0)..(y + h as i32).min(height as i32) {
            for xx in x.max(0)..(x + w as i32).min(width as i32) {
                let at = yy as usize * width + xx as usize;
                alpha[at] = alpha[at].max(c.a());
            }
        }
    });
    Some(Picture { width, height, alpha })
}

struct Shared {
    catalog: OnceLock<Arc<Catalog>>,
    rows: Mutex<HashMap<String, Arc<Row>>>,
    /// Rows asked for, first first, and the scale last asked for.
    wanted: Mutex<(VecDeque<String>, Option<f32>)>,
    signal: Condvar,
    made: AtomicU64,
}

fn shared() -> &'static Arc<Shared> {
    static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
    SHARED.get_or_init(|| {
        let shared = Arc::new(Shared {
            catalog: OnceLock::new(),
            rows: Mutex::new(HashMap::new()),
            wanted: Mutex::new((VecDeque::new(), None)),
            signal: Condvar::new(),
            made: AtomicU64::new(0),
        });
        let worker = shared.clone();
        let _ = std::thread::Builder::new().name("font list".into()).spawn(move || work(&worker));
        shared
    })
}

/// The fonts read on their own thread, then the rows drawn: those asked
/// for first, then all the others, ahead of being shown.
fn work(shared: &Shared) {
    let mut fonts = crate::text::system_fonts();
    let catalog = Arc::new(read_catalog(fonts.db()));
    let _ = shared.catalog.set(catalog.clone());
    shared.made.fetch_add(1, Ordering::Relaxed);
    let mut cache = SwashCache::new();
    let mut ahead = 0usize;
    loop {
        let (family, scale) = {
            let mut wanted = shared.wanted.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(scale) = wanted.1 {
                    if let Some(f) = wanted.0.pop_front() {
                        break (f, scale);
                    }
                    if ahead < catalog.families.len() {
                        ahead += 1;
                        break (catalog.families[ahead - 1].name.clone(), scale);
                    }
                }
                wanted = shared.signal.wait(wanted).unwrap_or_else(|e| e.into_inner());
            }
        };
        let done = shared.rows.lock().unwrap_or_else(|e| e.into_inner()).get(&family).is_some_and(|r| r.scale == scale);
        if done {
            continue;
        }
        let Some(i) = catalog.find(&family) else { continue };
        let f = &catalog.families[i];
        let px = ROW_TEXT * scale;
        let row = Row {
            scale,
            name: if f.latin { draw_text(&mut fonts, &mut cache, &f.name, &f.name, px) } else { None },
            sample: draw_text(&mut fonts, &mut cache, &f.name, f.sample, px),
        };
        shared.rows.lock().unwrap_or_else(|e| e.into_inner()).insert(family, Arc::new(row));
        shared.made.fetch_add(1, Ordering::Relaxed);
    }
}

/// The catalog, once read (the first call starts reading it).
pub fn catalog() -> Option<Arc<Catalog>> {
    shared().catalog.get().cloned()
}

/// A family's row drawn at `scale`, if it is drawn yet; asked for if not.
pub fn row(family: &str, scale: f32) -> Option<Arc<Row>> {
    let shared = shared();
    if let Some(r) = shared.rows.lock().unwrap_or_else(|e| e.into_inner()).get(family) {
        if r.scale == scale {
            return Some(r.clone());
        }
    }
    let mut wanted = shared.wanted.lock().unwrap_or_else(|e| e.into_inner());
    if wanted.1 != Some(scale) {
        wanted.1 = Some(scale);
        wanted.0.clear();
    }
    if !wanted.0.iter().any(|f| f == family) {
        wanted.0.push_front(family.to_owned());
    }
    shared.signal.notify_one();
    None
}

/// How many rows (and catalogs) have been made: when it moves, there is
/// more to show.
pub fn made() -> u64 {
    shared().made.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The system's families read and grouped: Arial is Latin with its
    /// faces named, a Japanese family stands among the Japanese ones, and
    /// a row is drawn in its own face.
    #[test]
    #[cfg_attr(target_os = "android", ignore = "Android has no list of them to ask for: its folder is read (fontplaces.rs)")]
    fn families_grouped() {
        let mut fonts = FontSystem::new();
        let catalog = read_catalog(fonts.db());
        assert!(catalog.families.len() > 10, "{} families", catalog.families.len());
        // Arial sets Hebrew and Arabic too, so it stands with them, as in
        // the Qt list; a family is in one group unless it sets CJK.
        let arial = catalog.find("arial").expect("Arial");
        let f = &catalog.families[arial];
        let among: Vec<usize> = (0..catalog.groups.len()).filter(|&g| catalog.groups[g].families.contains(&arial)).collect();
        assert!(f.latin && among.len() == 1 && f.sample == GROUPS[among[0]].1, "{among:?}");
        assert!(!catalog.groups[6].families.is_empty());
        assert!(f.styles.iter().any(|s| s.name == "Regular" && s.weight == 400 && !s.italic), "{:?}", f.styles);
        assert!(f.styles.iter().any(|s| s.name == "Bold Italic" && s.weight == 700 && s.italic), "{:?}", f.styles);
        assert!(!f.styles.iter().any(|s| s.name.contains("Narrow")), "{:?}", f.styles);
        if let Some(yu) = catalog.find("Yu Gothic") {
            assert!(catalog.groups[0].families.contains(&yu));
            assert_eq!(catalog.families[yu].sample, GROUPS[0].1);
        }
        let mut cache = SwashCache::new();
        let p = draw_text(&mut fonts, &mut cache, "Arial", "Arial", 15.0).expect("drawn");
        assert!(p.width > 20 && p.height >= 15 && p.alpha.iter().any(|&a| a > 200), "{}x{}", p.width, p.height);
        // The background list: read, then a row asked for comes.
        let began = std::time::Instant::now();
        while catalog_ready().is_none() && began.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut drawn = None;
        while drawn.is_none() && began.elapsed().as_secs() < 30 {
            drawn = row("Arial", 1.0);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(drawn.is_some_and(|r| r.name.is_some()));
    }

    /// A variable family comes in its named instances: Bahnschrift's Light
    /// to Bold, its condensed ones left out.
    #[test]
    fn a_variable_family_lists_its_instances() {
        let catalog = read_catalog(FontSystem::new().db());
        let styles: Vec<(&str, u16)> = catalog.styles("Bahnschrift").iter().map(|s| (s.name.as_str(), s.weight)).collect();
        if styles.is_empty() {
            return;
        }
        assert!(styles.contains(&("Light", 300)) && styles.contains(&("Bold", 700)), "{styles:?}");
        assert!(!styles.iter().any(|(n, _)| n.contains("Condensed")), "{styles:?}");
    }

    fn catalog_ready() -> Option<Arc<Catalog>> {
        catalog()
    }

    /// How the system's families fall into the groups (run by hand:
    /// `-- --ignored font_groups --nocapture`).
    #[test]
    #[ignore]
    fn font_groups() {
        let fonts = FontSystem::new();
        let began = std::time::Instant::now();
        let catalog = read_catalog(fonts.db());
        println!("{} families read in {} ms", catalog.families.len(), began.elapsed().as_millis());
        for g in &catalog.groups {
            let names: Vec<&str> = g.families.iter().take(12).map(|&i| catalog.families[i].name.as_str()).collect();
            println!("{}: {} -- {}", g.title, g.families.len(), names.join(", "));
        }
        for name in ["Arial", "Segoe UI", "Yu Gothic", "Malgun Gothic", "Microsoft YaHei"] {
            if let Some(i) = catalog.find(name) {
                let styles: Vec<&str> = catalog.families[i].styles.iter().map(|s| s.name.as_str()).collect();
                println!("{name}: {}", styles.join(" / "));
            }
        }
    }
}
