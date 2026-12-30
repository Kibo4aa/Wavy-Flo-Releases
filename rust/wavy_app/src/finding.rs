//! How well a few letters typed find a thing by its name: as the name begins, by the
//! beginnings of its words run together ("gb", "gaubl": Gaussian Blur), by the short name the
//! person gave it, by what other programs call it, with one letter typed wrong, or by where
//! it is filed. Little enough work to ask it of every effect there is at every letter.

/// What a thing can be found by.
pub struct Names<'a> {
    pub name: &'a str,
    /// The person's own short name for it; "" for none.
    pub nick: &'a str,
    /// What else it is called.
    pub also: &'a [&'static str],
    /// Where it is filed.
    pub place: &'a str,
}

/// By what a thing was found, the best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum How {
    /// Its short name, all of it.
    Nick,
    /// Its name, all of it.
    Whole,
    /// What else it is called, all of it: "blur" is Gaussian Blur before all that blurs.
    AlsoWhole,
    /// The beginning of its short name.
    NickBegins,
    /// The beginning of its name.
    Begins,
    /// Words of its name, whole.
    Word,
    /// The beginnings of its words, from the first on.
    Initials,
    /// The beginnings of some of its words.
    Words,
    /// Letters inside its name.
    Within,
    /// The beginning of what else it is called.
    AlsoBegins,
    AlsoWithin,
    /// Its name, one letter of a word typed wrong.
    Slip,
    /// Where it is filed.
    Place,
}

/// A thing found.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub how: How,
    /// The letters of its name that were typed, by their place in it.
    pub letters: Vec<usize>,
    /// The other name it was found by.
    pub also: Option<&'static str>,
}

/// What was typed, read once for all it is asked of.
pub struct Typed {
    /// All of it: small letters and numbers, a space between two words.
    whole: String,
    words: Vec<Vec<char>>,
    /// Its letters and numbers run together.
    run: Vec<char>,
}

/// A name's letters as they are compared, and where a word of it begins: after a space or a
/// sign, or at a capital in the middle of one ("BlurMotion").
struct Letters {
    small: Vec<char>,
    begins: Vec<bool>,
}

fn small(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Words alone: small letters and numbers, one space for all that lies between them.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            out.push(small(c));
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.truncate(out.trim_end().len());
    out
}

impl Letters {
    fn of(name: &str) -> Letters {
        let all: Vec<char> = name.chars().collect();
        let begins = (0..all.len())
            .map(|i| {
                let before = i.checked_sub(1).map(|k| all[k]);
                all[i].is_alphanumeric() && before.is_none_or(|b| !b.is_alphanumeric() || (all[i].is_uppercase() && !b.is_uppercase()))
            })
            .collect();
        Letters { small: all.into_iter().map(small).collect(), begins }
    }

    /// The places of the words' first letters.
    fn starts(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.begins.len()).filter(|&i| self.begins[i])
    }

    /// Where `run` is as the beginnings of words run together: each letter goes on from the
    /// one before it or begins a later word, the first one begins the first word (`first`) or
    /// any. The place of each.
    fn initials(&self, run: &[char], first: bool) -> Option<Vec<usize>> {
        // What was tried in vain: this much typed still to find from here on.
        let mut vain = vec![false; (run.len() + 1) * (self.small.len() + 1)];
        self.starts().take(if first { 1 } else { usize::MAX }).filter(|&i| self.small[i] == run[0]).find_map(|i| {
            let mut out = vec![i];
            self.goes_on(run, 1, i + 1, &mut vain, &mut out).then_some(out)
        })
    }

    fn goes_on(&self, run: &[char], n: usize, at: usize, vain: &mut [bool], out: &mut Vec<usize>) -> bool {
        let Some(&c) = run.get(n) else { return true };
        let key = n * (self.small.len() + 1) + at;
        if vain[key] {
            return false;
        }
        for i in at..self.small.len() {
            if self.small[i] == c && (i == at || self.begins[i]) {
                out.push(i);
                if self.goes_on(run, n + 1, i + 1, vain, out) {
                    return true;
                }
                out.pop();
            }
        }
        vain[key] = true;
        false
    }

    fn has_at(&self, i: usize, word: &[char]) -> bool {
        self.small[i..].starts_with(word)
    }

    /// Every word typed is a word of it, or begins one: the letters.
    fn words(&self, words: &[Vec<char>], whole: bool) -> Option<Vec<usize>> {
        let ends = |i: usize| self.begins.get(i) != Some(&false) || !self.small[i].is_alphanumeric();
        self.each(words, |w| self.starts().find(|&i| self.has_at(i, w) && (!whole || ends(i + w.len()))))
    }

    /// Every word typed is in it somewhere: the letters.
    fn within(&self, words: &[Vec<char>]) -> Option<Vec<usize>> {
        self.each(words, |w| (0..self.small.len()).find(|&i| self.has_at(i, w)))
    }

    fn each(&self, words: &[Vec<char>], place: impl Fn(&[char]) -> Option<usize>) -> Option<Vec<usize>> {
        let mut out = Vec::new();
        for w in words {
            let at = place(w)?;
            out.extend(at..at + w.len());
        }
        out.sort_unstable();
        out.dedup();
        Some(out)
    }

    /// Every word typed begins a word of it but for one letter wrong in one or more.
    fn slips(&self, words: &[Vec<char>]) -> bool {
        words.iter().all(|w| self.starts().any(|i| self.has_at(i, w) || nearly(w, &self.small[i..])))
    }
}

/// Whether `typed` is how `word` begins, but for one letter: another in its place, one left
/// out, one too many, or two the wrong way round. Its first letter is right, and there are
/// letters enough to tell by.
fn nearly(typed: &[char], word: &[char]) -> bool {
    if typed.len() < 4 || word.first() != typed.first() {
        return false;
    }
    let Some(i) = (0..typed.len()).find(|&i| word.get(i) != Some(&typed[i])) else { return true };
    let after = |n: usize| word.get(n..).unwrap_or_default();
    let (rest, there) = (&typed[i + 1..], after(i));
    after(i + 1).starts_with(rest)
        || after(i + 1).starts_with(&typed[i..])
        || there.starts_with(rest)
        || (there.len() > 1 && rest.first() == Some(&there[0]) && there[1] == typed[i] && after(i + 2).starts_with(&rest[1..]))
}

impl Typed {
    pub fn of(text: &str) -> Typed {
        let whole = plain(text);
        let words: Vec<Vec<char>> = whole.split(' ').filter(|w| !w.is_empty()).map(|w| w.chars().collect()).collect();
        Typed { run: words.concat(), words, whole }
    }

    pub fn is_empty(&self) -> bool {
        self.run.is_empty()
    }

    /// Its words, in small letters and without signs.
    pub fn words(&self) -> &str {
        &self.whole
    }

    /// Whether, and by what, it finds a thing.
    pub fn finds(&self, names: &Names) -> Option<Found> {
        if self.is_empty() {
            return None;
        }
        let found = |how, letters| Some(Found { how, letters, also: None });
        let (name, nick, letters) = (plain(names.name), plain(names.nick), Letters::of(names.name));
        // (Marked as typed: the name's own signs are passed over.)
        let begins = || letters.initials(&self.run, true).unwrap_or_default();
        if !nick.is_empty() && nick == self.whole {
            return found(How::Nick, Vec::new());
        }
        if name == self.whole {
            return found(How::Whole, begins());
        }
        if let Some(also) = names.also.iter().find(|a| plain(a) == self.whole) {
            // (Told only where its own name does not say as much.)
            let own = letters.initials(&self.run, true).or_else(|| letters.within(&self.words));
            return Some(Found { how: How::AlsoWhole, also: own.is_none().then_some(*also), letters: own.unwrap_or_default() });
        }
        if nick.starts_with(&self.whole) {
            return found(How::NickBegins, Vec::new());
        }
        if name.starts_with(&self.whole) {
            return found(How::Begins, begins());
        }
        if let Some(at) = letters.words(&self.words, true) {
            return found(How::Word, at);
        }
        if let Some(at) = letters.initials(&self.run, true) {
            return found(How::Initials, at);
        }
        if let Some(at) = letters.words(&self.words, false).or_else(|| letters.initials(&self.run, false)) {
            return found(How::Words, at);
        }
        if let Some(at) = letters.within(&self.words) {
            return found(How::Within, at);
        }
        let also = |how, is: &dyn Fn(&Letters, &str) -> bool| names.also.iter().find(|a| is(&Letters::of(a), &plain(a))).map(|a| Found { how, letters: Vec::new(), also: Some(a) });
        also(How::AlsoBegins, &|l, a| a.starts_with(&self.whole) || l.initials(&self.run, true).is_some())
            .or_else(|| also(How::AlsoWithin, &|l, _| l.within(&self.words).is_some()))
            .or_else(|| letters.slips(&self.words).then(|| Found { how: How::Slip, letters: Vec::new(), also: None }))
            .or_else(|| {
                let filed = format!("{} {name}", plain(names.place));
                self.whole.split(' ').all(|w| filed.contains(w)).then(|| Found { how: How::Place, letters: Vec::new(), also: None })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn how(typed: &str, name: &str) -> Option<How> {
        Typed::of(typed).finds(&Names { name, nick: "", also: &[], place: "Stylize" }).map(|f| f.how)
    }

    #[test]
    fn a_few_letters_find_a_name() {
        assert_eq!(how("glow", "Glow"), Some(How::Whole));
        assert_eq!(how("gau", "Gaussian Blur"), Some(How::Begins));
        assert_eq!(how("GAUSSIAN B", "Gaussian Blur"), Some(How::Begins));
        // The words' beginnings, run together or not.
        for typed in ["gb", "gaubl", "gblur", "gau bl"] {
            assert_eq!(how(typed, "Gaussian Blur"), Some(How::Initials), "{typed}");
        }
        assert_eq!(how("turdis", "Turbulent Displace"), Some(How::Initials));
        // A word of it goes before the beginnings of two: "pin" is Corner Pin, not Pop In.
        assert_eq!(how("blur", "Gaussian Blur"), Some(How::Word));
        assert_eq!(how("blur gaussian", "Gaussian Blur"), Some(How::Word));
        assert_eq!(how("pin", "Pop In"), Some(How::Initials));
        assert_eq!(how("blur gau", "Gaussian Blur"), Some(How::Words));
        assert_eq!(how("blu", "Gaussian Blur"), Some(How::Words));
        assert_eq!(how("cc", "Three-Way Color Corrector"), Some(How::Words));
        assert_eq!(how("ussi", "Gaussian Blur"), Some(How::Within));
        assert_eq!(how("styl", "Gaussian Blur"), Some(How::Place));
        assert_eq!(how("zq", "Gaussian Blur"), None);
        assert_eq!(how("", "Gaussian Blur"), None);
        assert_eq!(how(" - ", "Gaussian Blur"), None);
    }

    /// Signs do not have to be typed, nor a capital inside a plug-in's name be a word apart.
    #[test]
    fn signs_and_capitals_part_words() {
        assert_eq!(how("black white", "Black & White"), Some(How::Whole));
        assert_eq!(how("b&w", "Black & White"), Some(How::Initials));
        assert_eq!(how("hue sat", "Hue/Saturation"), Some(How::Begins));
        assert_eq!(how("4color", "4-Color Gradient"), Some(How::Initials));
        assert_eq!(how("motion", "S_BlurMotion"), Some(How::Word));
        assert_eq!(how("blur", "S_BlurMotion"), Some(How::Word));
        assert_eq!(how("bm", "S_BlurMotion"), Some(How::Words));
    }

    #[test]
    fn one_letter_typed_wrong_still_finds_it() {
        for typed in ["guassian", "gausian", "gausssian", "gaussien", "guassian blur"] {
            assert_eq!(how(typed, "Gaussian Blur"), Some(How::Slip), "{typed}");
        }
        // Two wrong, the first one wrong, or too few to tell by: not it.
        for typed in ["guasian", "blaussian", "gua", "glos"] {
            assert_eq!(how(typed, "Gaussian Blur"), None, "{typed}");
        }
        assert_eq!(how("glwo", "Glow"), Some(How::Slip));
    }

    #[test]
    fn short_names_and_other_programs_names_find_it() {
        let names = Names { name: "Pixelate", nick: "px", also: &["Mosaic"], place: "Stylize" };
        let of = |typed: &str| Typed::of(typed).finds(&names).map(|f| (f.how, f.also));
        assert_eq!(of("px"), Some((How::Nick, None)));
        assert_eq!(of("p"), Some((How::NickBegins, None)), "the person's own name for it goes first");
        assert_eq!(of("pi"), Some((How::Begins, None)));
        assert_eq!(of("mosaic"), Some((How::AlsoWhole, Some("Mosaic"))));
        assert_eq!(of("mos"), Some((How::AlsoBegins, Some("Mosaic"))));
        assert_eq!(of("saic"), Some((How::AlsoWithin, Some("Mosaic"))));
        // Its own name says it already.
        let blur = Typed::of("blur").finds(&Names { name: "Gaussian Blur", nick: "", also: &["Fast Blur", "Blur"], place: "" });
        assert_eq!(blur, Some(Found { how: How::AlsoWhole, letters: vec![9, 10, 11, 12], also: None }));
    }

    /// The letters that were typed, for the list to show.
    #[test]
    fn the_letters_found_are_told() {
        let at = |typed: &str, name: &str| Typed::of(typed).finds(&Names { name, nick: "", also: &[], place: "" }).map(|f| f.letters);
        assert_eq!(at("gb", "Gaussian Blur"), Some(vec![0, 9]));
        assert_eq!(at("gaubl", "Gaussian Blur"), Some(vec![0, 1, 2, 9, 10]));
        assert_eq!(at("blur", "Gaussian Blur"), Some(vec![9, 10, 11, 12]));
        assert_eq!(at("black white", "Black & White"), Some(vec![0, 1, 2, 3, 4, 8, 9, 10, 11, 12]));
        assert_eq!(at("ussi", "Gaussian Blur"), Some(vec![2, 3, 4, 5]));
    }

    /// Names made to be tried in every way there is take no time all the same.
    #[test]
    fn nothing_typed_takes_long() {
        let name = "a".repeat(20) + &" a".repeat(40);
        let typed = Typed::of(&("a".repeat(50) + "b"));
        let began = std::time::Instant::now();
        assert!(typed.finds(&Names { name: &name, nick: "", also: &[], place: "" }).is_none());
        assert!(began.elapsed().as_millis() < 200);
    }
}
