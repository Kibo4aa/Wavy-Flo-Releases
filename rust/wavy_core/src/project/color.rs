//! A colour as a project keeps it: what Qt's QColor is to engine.cpp -- four
//! 16-bit channels, or no colour at all -- read from the text a project file
//! holds as `QColor(QString)` reads it, and named as `QColor::name()` names
//! it. The names Qt knows were taken from Qt itself (QColor::colorNames(),
//! Qt 6.8.3), and `--precision-self-test` asks Qt again on every run.

/// A QColor of the Rgb kind, or the invalid one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub valid: bool,
    pub alpha: u16,
    pub red: u16,
    pub green: u16,
    pub blue: u16,
}

/// Qt's named colours, sorted, as QColor::colorNames() lists them: the name
/// and its AARRGGBB.
const NAMED: [(&[u8], u32); 148] = [
    (b"aliceblue", 0xfff0f8ff), (b"antiquewhite", 0xfffaebd7), (b"aqua", 0xff00ffff),
    (b"aquamarine", 0xff7fffd4), (b"azure", 0xfff0ffff), (b"beige", 0xfff5f5dc),
    (b"bisque", 0xffffe4c4), (b"black", 0xff000000), (b"blanchedalmond", 0xffffebcd),
    (b"blue", 0xff0000ff), (b"blueviolet", 0xff8a2be2), (b"brown", 0xffa52a2a),
    (b"burlywood", 0xffdeb887), (b"cadetblue", 0xff5f9ea0), (b"chartreuse", 0xff7fff00),
    (b"chocolate", 0xffd2691e), (b"coral", 0xffff7f50), (b"cornflowerblue", 0xff6495ed),
    (b"cornsilk", 0xfffff8dc), (b"crimson", 0xffdc143c), (b"cyan", 0xff00ffff),
    (b"darkblue", 0xff00008b), (b"darkcyan", 0xff008b8b), (b"darkgoldenrod", 0xffb8860b),
    (b"darkgray", 0xffa9a9a9), (b"darkgreen", 0xff006400), (b"darkgrey", 0xffa9a9a9),
    (b"darkkhaki", 0xffbdb76b), (b"darkmagenta", 0xff8b008b), (b"darkolivegreen", 0xff556b2f),
    (b"darkorange", 0xffff8c00), (b"darkorchid", 0xff9932cc), (b"darkred", 0xff8b0000),
    (b"darksalmon", 0xffe9967a), (b"darkseagreen", 0xff8fbc8f), (b"darkslateblue", 0xff483d8b),
    (b"darkslategray", 0xff2f4f4f), (b"darkslategrey", 0xff2f4f4f), (b"darkturquoise", 0xff00ced1),
    (b"darkviolet", 0xff9400d3), (b"deeppink", 0xffff1493), (b"deepskyblue", 0xff00bfff),
    (b"dimgray", 0xff696969), (b"dimgrey", 0xff696969), (b"dodgerblue", 0xff1e90ff),
    (b"firebrick", 0xffb22222), (b"floralwhite", 0xfffffaf0), (b"forestgreen", 0xff228b22),
    (b"fuchsia", 0xffff00ff), (b"gainsboro", 0xffdcdcdc), (b"ghostwhite", 0xfff8f8ff),
    (b"gold", 0xffffd700), (b"goldenrod", 0xffdaa520), (b"gray", 0xff808080),
    (b"green", 0xff008000), (b"greenyellow", 0xffadff2f), (b"grey", 0xff808080),
    (b"honeydew", 0xfff0fff0), (b"hotpink", 0xffff69b4), (b"indianred", 0xffcd5c5c),
    (b"indigo", 0xff4b0082), (b"ivory", 0xfffffff0), (b"khaki", 0xfff0e68c),
    (b"lavender", 0xffe6e6fa), (b"lavenderblush", 0xfffff0f5), (b"lawngreen", 0xff7cfc00),
    (b"lemonchiffon", 0xfffffacd), (b"lightblue", 0xffadd8e6), (b"lightcoral", 0xfff08080),
    (b"lightcyan", 0xffe0ffff), (b"lightgoldenrodyellow", 0xfffafad2), (b"lightgray", 0xffd3d3d3),
    (b"lightgreen", 0xff90ee90), (b"lightgrey", 0xffd3d3d3), (b"lightpink", 0xffffb6c1),
    (b"lightsalmon", 0xffffa07a), (b"lightseagreen", 0xff20b2aa), (b"lightskyblue", 0xff87cefa),
    (b"lightslategray", 0xff778899), (b"lightslategrey", 0xff778899), (b"lightsteelblue", 0xffb0c4de),
    (b"lightyellow", 0xffffffe0), (b"lime", 0xff00ff00), (b"limegreen", 0xff32cd32),
    (b"linen", 0xfffaf0e6), (b"magenta", 0xffff00ff), (b"maroon", 0xff800000),
    (b"mediumaquamarine", 0xff66cdaa), (b"mediumblue", 0xff0000cd), (b"mediumorchid", 0xffba55d3),
    (b"mediumpurple", 0xff9370db), (b"mediumseagreen", 0xff3cb371), (b"mediumslateblue", 0xff7b68ee),
    (b"mediumspringgreen", 0xff00fa9a), (b"mediumturquoise", 0xff48d1cc), (b"mediumvioletred", 0xffc71585),
    (b"midnightblue", 0xff191970), (b"mintcream", 0xfff5fffa), (b"mistyrose", 0xffffe4e1),
    (b"moccasin", 0xffffe4b5), (b"navajowhite", 0xffffdead), (b"navy", 0xff000080),
    (b"oldlace", 0xfffdf5e6), (b"olive", 0xff808000), (b"olivedrab", 0xff6b8e23),
    (b"orange", 0xffffa500), (b"orangered", 0xffff4500), (b"orchid", 0xffda70d6),
    (b"palegoldenrod", 0xffeee8aa), (b"palegreen", 0xff98fb98), (b"paleturquoise", 0xffafeeee),
    (b"palevioletred", 0xffdb7093), (b"papayawhip", 0xffffefd5), (b"peachpuff", 0xffffdab9),
    (b"peru", 0xffcd853f), (b"pink", 0xffffc0cb), (b"plum", 0xffdda0dd),
    (b"powderblue", 0xffb0e0e6), (b"purple", 0xff800080), (b"red", 0xffff0000),
    (b"rosybrown", 0xffbc8f8f), (b"royalblue", 0xff4169e1), (b"saddlebrown", 0xff8b4513),
    (b"salmon", 0xfffa8072), (b"sandybrown", 0xfff4a460), (b"seagreen", 0xff2e8b57),
    (b"seashell", 0xfffff5ee), (b"sienna", 0xffa0522d), (b"silver", 0xffc0c0c0),
    (b"skyblue", 0xff87ceeb), (b"slateblue", 0xff6a5acd), (b"slategray", 0xff708090),
    (b"slategrey", 0xff708090), (b"snow", 0xfffffafa), (b"springgreen", 0xff00ff7f),
    (b"steelblue", 0xff4682b4), (b"tan", 0xffd2b48c), (b"teal", 0xff008080),
    (b"thistle", 0xffd8bfd8), (b"tomato", 0xffff6347), (b"transparent", 0x00000000),
    (b"turquoise", 0xff40e0d0), (b"violet", 0xffee82ee), (b"wheat", 0xfff5deb3),
    (b"white", 0xffffffff), (b"whitesmoke", 0xfff5f5f5), (b"yellow", 0xffffff00),
    (b"yellowgreen", 0xff9acd32),
];

/// A hex digit's value, as QtMiscUtils::fromHex.
fn hex(u: u16) -> Option<u32> {
    match u {
        0x30..=0x39 => Some(u32::from(u) - 0x30),
        0x61..=0x66 => Some(u32::from(u) - 0x61 + 10),
        0x41..=0x46 => Some(u32::from(u) - 0x41 + 10),
        _ => None,
    }
}

/// `n` hex digits as one number (qcolor.cpp's hex2int).
fn hex_number(units: &[u16]) -> Option<u32> {
    units.iter().try_fold(0u32, |v, &u| Some(v * 16 + hex(u)?))
}

/// A 16-bit channel as the 8 bits `QColor::rgba()` gives: rounded.
fn to8(v: u16) -> u32 {
    (u32::from(v) + 128) / 257
}

impl Color {
    /// `QColor()`: no colour. It still names itself black.
    pub const INVALID: Color = Color { valid: false, alpha: 0xffff, red: 0, green: 0, blue: 0 };
    /// `Qt::black`, `Qt::white`.
    pub const BLACK: Color = Color { valid: true, alpha: 0xffff, red: 0, green: 0, blue: 0 };
    pub const WHITE: Color = Color { valid: true, alpha: 0xffff, red: 0xffff, green: 0xffff, blue: 0xffff };

    /// A colour of 8-bit channels (`QColor(r, g, b, a)`).
    pub const fn rgba8(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { valid: true, alpha: a as u16 * 0x101, red: r as u16 * 0x101, green: g as u16 * 0x101, blue: b as u16 * 0x101 }
    }

    /// From AARRGGBB (`QColor::fromRgba`).
    pub const fn from_argb(v: u32) -> Color {
        Color::rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, (v >> 24) as u8)
    }

    /// `QColor(text)`: "#rgb", "#rrggbb", "#aarrggbb", "#rrrgggbbb",
    /// "#rrrrggggbbbb", or one of Qt's names, any case, spaces and tabs
    /// anywhere; anything else is no colour.
    pub fn from_name(text: &[u16]) -> Color {
        if text.is_empty() {
            return Color::INVALID;
        }
        if text[0] == u16::from(b'#') {
            return Color::from_hex(&text[1..]).unwrap_or(Color::INVALID);
        }
        Color::from_named(text).unwrap_or(Color::INVALID)
    }

    pub fn from_str(text: &str) -> Color {
        Color::from_name(&text.encode_utf16().collect::<Vec<u16>>())
    }

    fn from_hex(digits: &[u16]) -> Option<Color> {
        let (a, r, g, b) = match digits.len() {
            3 => {
                let c = |i: usize| hex_number(&digits[i..i + 1]).map(|v| v * 0x1111);
                (0xffff, c(0)?, c(1)?, c(2)?)
            }
            6 => {
                let c = |i: usize| hex_number(&digits[i..i + 2]).map(|v| v * 0x101);
                (0xffff, c(0)?, c(2)?, c(4)?)
            }
            8 => {
                let c = |i: usize| hex_number(&digits[i..i + 2]).map(|v| v * 0x101);
                (c(0)?, c(2)?, c(4)?, c(6)?)
            }
            9 => {
                let c = |i: usize| hex_number(&digits[i..i + 3]).map(|v| (v << 4) | (v >> 8));
                (0xffff, c(0)?, c(3)?, c(6)?)
            }
            12 => {
                let c = |i: usize| hex_number(&digits[i..i + 4]);
                (0xffff, c(0)?, c(4)?, c(8)?)
            }
            _ => return None,
        };
        Some(Color { valid: true, alpha: a as u16, red: r as u16, green: g as u16, blue: b as u16 })
    }

    fn from_named(text: &[u16]) -> Option<Color> {
        if text.len() > 255 {
            return None;
        }
        let mut name = Vec::with_capacity(text.len());
        for &u in text {
            if u == u16::from(b' ') || u == u16::from(b'\t') {
                continue;
            }
            // QChar::toLatin1: anything past Latin-1 is a NUL.
            name.push(if u > 0xff { 0 } else { (u as u8).to_ascii_lowercase() });
        }
        // Compared as a C string: a NUL ends the name.
        if let Some(end) = name.iter().position(|&c| c == 0) {
            name.truncate(end);
        }
        NAMED.binary_search_by(|&(n, _)| n.cmp(&name[..])).ok().map(|at| Color::from_argb(NAMED[at].1))
    }

    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// `QColor::rgba()`: AARRGGBB, each channel rounded to 8 bits.
    pub fn rgba(&self) -> u32 {
        to8(self.alpha) << 24 | to8(self.red) << 16 | to8(self.green) << 8 | to8(self.blue)
    }

    /// `QColor::name()`: "#rrggbb".
    pub fn name(&self) -> String {
        format!("#{:06x}", self.rgba() & 0xff_ffff)
    }

    /// `QColor::name(QColor::HexArgb)`: "#aarrggbb".
    pub fn name_argb(&self) -> String {
        format!("#{:08x}", self.rgba())
    }

    /// The channels as 0 to 1 (`QColor::redF()` and the rest).
    pub fn rgba_f(&self) -> [f32; 4] {
        let f = |v: u16| f32::from(v) / 65535.0;
        [f(self.red), f(self.green), f(self.blue), f(self.alpha)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(t: &str) -> Color {
        Color::from_str(t)
    }

    /// What Qt 6.8.3 answered for these (scratchpad probe of QColor).
    #[test]
    fn read_as_qt() {
        assert!(!c("").valid && !c("#").valid && !c("#ffff").valid && !c("#1234567").valid);
        assert_eq!(c("#123456789"), Color { valid: true, alpha: 0xffff, red: 0x1231, green: 0x4564, blue: 0x7897 });
        assert_eq!(c("#123456789").name(), "#124578");
        assert_eq!(c("#123456789abc").name(), "#12569a");
        assert_eq!(c("#12345678").name_argb(), "#12345678");
        assert_eq!(c(" r E d ").name_argb(), "#ffff0000");
        assert_eq!(c("re\td"), c("red"));
        assert_eq!(c("Transparent").name_argb(), "#00000000");
        assert!(!c("#ff0000 ").valid && !c(" #ff0000").valid);
        assert!(c("red\u{0}").valid && !c("r\u{0}ed").valid && !c("r\u{165}d").valid && !c("\u{212A}haki").valid);
        // Past Latin-1 is a NUL to Qt, which ends the name there.
        assert!(c("red\u{155}xyz").valid && c("Khaki\u{133}").valid);
        assert_eq!(Color::INVALID.name(), "#000000");
        assert_eq!(Color::INVALID.name_argb(), "#ff000000");
        let mut long = " ".repeat(252);
        long.push_str("red");
        assert!(c(&long).valid);
        long.insert(0, ' ');
        assert!(!c(&long).valid);
    }

    #[test]
    fn eight_bits_rounded() {
        let named = |v: u16| Color { valid: true, alpha: 0xffff, red: v, green: 0, blue: 0 }.name();
        assert_eq!(named(0x0080), "#000000");
        assert_eq!(named(0x0081), "#010000");
        assert_eq!(named(0xffff), "#ff0000");
    }
}
