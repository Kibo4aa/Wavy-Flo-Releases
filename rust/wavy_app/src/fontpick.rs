//! The Font of a text layer (main.cpp's GroupedFontPicker): a field to
//! search in, over a list of the system's families -- each set in its own
//! face beside a sample of the script it sets, grouped by script, with
//! favourites. The layer shows the family the list is on until one is
//! picked, and goes back to its own when none is.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, Align2, Color32, FontId, Key, Modifiers, Order, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Vec2};
use wavy_core::project::Wtf8;
use wavy_render::fonts::{self, Catalog, Style};
use wavy_render::rich::Setting;

use crate::app::State;
use crate::params;
use crate::theme::{self, hex};
use crate::touch::small::Held as _;

/// A row of the list, in points.
const ROW: f32 = 26.0;

/// A row of the list: the Favorites heading, or a family by its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Heading,
    Family(usize),
}

/// The pictures of a family's row, on the card.
struct Pictures {
    scale: f32,
    name: Option<(TextureHandle, Vec2)>,
    sample: Option<(TextureHandle, Vec2)>,
}

pub struct Picker {
    open: bool,
    /// The layer the list is open for.
    layer: usize,
    search: String,
    /// The group shown: -2 the favourites, -1 all of them, else one group.
    group: i32,
    favourites: BTreeSet<String>,
    /// The family the keys and the pointer are on.
    current: Option<usize>,
    /// Where the list is to be scrolled to show `current`: the middle
    /// (as it opens) or just in sight (as the keys move it).
    reveal: Option<bool>,
    /// The layer showing another family than its own: its id, its own, and
    /// its own letter-by-letter text.
    preview: Option<(Wtf8, Wtf8, Wtf8)>,
    previewed: Option<usize>,
    pictures: HashMap<usize, Pictures>,
    /// Where the list and its field were last drawn.
    popup: Rect,
    field: Rect,
    /// The pass the field was last drawn in: a list whose field is gone
    /// (another layer chosen, the panel closed) is closed too.
    drawn: u64,
    /// How far the list was scrolled, and how tall it showed.
    offset: f32,
    shown: f32,
    /// Opened as Wavy-Flo starts, for a screenshot (--open-font-list).
    pub open_at_start: bool,
    /// Whether Wavy-Flo's window had the keys last time the list was drawn.
    window: bool,
}

impl Default for Picker {
    fn default() -> Picker {
        Picker {
            open: false,
            layer: 0,
            search: String::new(),
            group: -1,
            favourites: BTreeSet::new(),
            current: None,
            reveal: None,
            preview: None,
            previewed: None,
            pictures: HashMap::new(),
            popup: Rect::NOTHING,
            field: Rect::NOTHING,
            drawn: 0,
            offset: 0.0,
            shown: 0.0,
            open_at_start: false,
            window: false,
        }
    }
}

impl Picker {
    /// The favourites kept when a new Main is begun.
    pub fn carried_over(&self) -> Picker {
        Picker { favourites: self.favourites.clone(), group: self.group, ..Picker::default() }
    }
}

/// The rows the list has (buildList): the favourites first (under their
/// heading when all are shown), then each group's families -- those whose
/// name has what is searched for. The field shows the layer's own family
/// as the list opens, and that searches for nothing.
pub fn items(catalog: &Catalog, search: &str, applied: &str, group: i32, favourites: &BTreeSet<String>) -> Vec<Item> {
    let wanted = if search.trim().eq_ignore_ascii_case(applied.trim()) { String::new() } else { search.trim().to_lowercase() };
    let fits = |i: usize| wanted.is_empty() || catalog.families[i].name.to_lowercase().contains(&wanted);
    let mut out = Vec::new();
    if (group == -1 || group == -2) && !favourites.is_empty() {
        if group == -1 {
            out.push(Item::Heading);
        }
        let mut chosen: Vec<usize> = favourites.iter().filter_map(|f| catalog.find(f)).collect();
        chosen.sort_by_cached_key(|&i| catalog.families[i].name.to_lowercase());
        chosen.dedup();
        out.extend(chosen.into_iter().filter(|&i| fits(i)).map(Item::Family));
    }
    for (g, list) in catalog.groups.iter().enumerate() {
        if group != -1 && group != g as i32 {
            continue;
        }
        out.extend(list.families.iter().copied().filter(|&i| fits(i)).map(Item::Family));
    }
    out
}

/// The face of a family a layer is set in: by its name, else the upright
/// face nearest Bold or Regular as `bold` says.
pub fn chosen_style(styles: &[Style], name: &str, bold: bool) -> Option<usize> {
    if let Some(i) = styles.iter().position(|s| s.name == name) {
        return Some(i);
    }
    let wanted = if bold { 700 } else { 400 };
    styles.iter().enumerate().min_by_key(|(_, s)| (i32::from(s.weight) - wanted).abs() + if s.italic { 1000 } else { 0 }).map(|(i, _)| i)
}

/// The Font field of text layer `li` in `at`, and its list when open.
pub fn field(ui: &mut egui::Ui, s: &mut State, li: usize, at: egui::Rect) {
    let ctx = ui.ctx().clone();
    let id = ui.make_persistent_id(("font field", li));
    if s.font_picker.open && s.font_picker.layer != li {
        close(s);
    }
    s.font_picker.drawn = ctx.cumulative_pass_nr();
    // The layer's own family -- not the one it shows while the list is on another.
    let applied = match &s.font_picker.preview {
        Some((layer, own, _)) if *layer == s.scene.layers[li].id => own.to_string(),
        _ => s.scene.layers[li].font.to_string(),
    };
    let catalog = fonts::catalog();
    // The keys that walk the list, taken before the field sees them.
    let focused = ui.memory(|m| m.has_focus(id));
    let mut step = 0i32;
    if s.font_picker.open && focused {
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                step = 1;
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                step = -1;
            }
        });
    }
    let mut text = if s.font_picker.open { s.font_picker.search.clone() } else { applied.clone() };
    let response = ui.put(at, egui::TextEdit::singleline(&mut text).id(id).hint_text("Search fonts\u{2026}").font(egui::FontId::proportional(11.0)).margin(egui::Margin::symmetric(7, 4)).desired_width(at.width()));
    s.font_picker.field = response.rect;
    let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    let start = std::mem::take(&mut s.font_picker.open_at_start);
    if !s.font_picker.open && (response.clicked() || response.gained_focus() || start) {
        open(s, li, &applied, catalog.as_deref());
        // All of the name chosen, so what is typed replaces it.
        if let Some(mut state) = egui::text_edit::TextEditState::load(&ctx, id) {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&applied)));
            state.store(&ctx, id);
        }
        if start {
            ui.memory_mut(|m| m.request_focus(id));
        }
    } else if response.changed() {
        if !s.font_picker.open {
            open(s, li, &applied, catalog.as_deref());
        }
        s.font_picker.search = text.clone();
        s.font_picker.current = None;
        s.font_picker.reveal = Some(false);
    }
    if !s.font_picker.open {
        return;
    }
    // The list goes when Wavy-Flo does, as another program comes to the front.
    let window = ui.input(|i| i.focused);
    let left = std::mem::replace(&mut s.font_picker.window, window) && !window;
    if escape || left {
        close(s);
        return;
    }
    // A press anywhere else closes it -- not one in a menu of its own rows.
    let pressed = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None });
    if let Some(at) = pressed {
        let inside = s.font_picker.popup.contains(at) || s.font_picker.field.contains(at);
        if !inside && !egui::Popup::is_any_open(&ctx) {
            close(s);
            return;
        }
    }
    let Some(catalog) = catalog else {
        // Still being read: said so where the list will be.
        let at = response.rect.left_bottom() + Vec2::new(0.0, 4.0);
        egui::Area::new(id.with("list")).order(Order::Foreground).fixed_pos(at).show(&ctx, |ui| {
            egui::Frame::new().fill(hex(0x222222)).stroke(Stroke::new(1.0, theme::HIGHLIGHT())).corner_radius(4).inner_margin(8).show(ui, |ui| {
                ui.label(RichText::new("Reading the fonts\u{2026}").color(theme::QUIET()));
            });
        });
        ctx.request_repaint_after(Duration::from_millis(100));
        return;
    };
    // Opened before the fonts were read: on the layer's own family now.
    if s.font_picker.current.is_none() && s.font_picker.reveal == Some(true) && s.font_picker.search.trim().eq_ignore_ascii_case(applied.trim()) {
        s.font_picker.current = catalog.find(&applied);
        s.font_picker.previewed = s.font_picker.current;
    }
    let rows = items(&catalog, &s.font_picker.search, &applied, s.font_picker.group, &s.font_picker.favourites);
    // The keys: the next family down or up, past the heading.
    if step != 0 {
        let here = s.font_picker.current.and_then(|c| rows.iter().position(|r| *r == Item::Family(c)));
        let mut at = here.map(|h| h as i32).unwrap_or(if step > 0 { -1 } else { rows.len() as i32 });
        loop {
            at += step;
            if at < 0 || at >= rows.len() as i32 {
                break;
            }
            if let Item::Family(f) = rows[at as usize] {
                s.font_picker.current = Some(f);
                s.font_picker.reveal = Some(false);
                break;
            }
        }
    }
    if enter {
        if let Some(f) = s.font_picker.current.filter(|c| rows.contains(&Item::Family(*c))) {
            let family = catalog.families[f].name.clone();
            pick(s, li, &family);
        } else {
            close(s);
        }
        return;
    }
    let picked = list(&ctx, id, s, &catalog, &rows, response.rect);
    if let Some(family) = picked {
        pick(s, li, &family);
        return;
    }
    // The field keeps the keys while the list is used.
    let over_list = ctx.input(|i| i.pointer.interact_pos()).is_some_and(|at| s.font_picker.popup.contains(at));
    if over_list && ctx.input(|i| i.pointer.any_pressed() || i.pointer.any_released()) {
        ui.memory_mut(|m| m.request_focus(id));
    }
    // The layer set in the family the list is on.
    if s.font_picker.current != s.font_picker.previewed {
        if let Some(f) = s.font_picker.current {
            let family = catalog.families[f].name.clone();
            preview(s, li, &family);
        }
        s.font_picker.previewed = s.font_picker.current;
    }
}

fn open(s: &mut State, li: usize, applied: &str, catalog: Option<&Catalog>) {
    let p = &mut s.font_picker;
    p.open = true;
    p.layer = li;
    p.search = applied.to_owned();
    p.current = catalog.and_then(|c| c.find(applied));
    p.previewed = p.current;
    p.reveal = Some(true);
    p.window = false;
}

/// The list closed; the layer back in its own family.
pub fn close(s: &mut State) {
    end_preview(s);
    let p = &mut s.font_picker;
    p.open = false;
    p.search.clear();
    p.current = None;
    p.previewed = None;
    p.reveal = None;
}

/// A family picked: the layer set in it, one step to undo.
fn pick(s: &mut State, li: usize, family: &str) {
    // The preview undone first, so undo goes back to the family that was
    // really there, not to the last one the list was on.
    close(s);
    if s.scene.layers.get(li).is_some_and(|l| l.font.to_string() != family) {
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.font = Wtf8::from(family);
            crate::richtext::whole_changed(l, &[Setting::Family]);
        });
    }
}

/// The layer shown in `family` for now (previewFont).
fn preview(s: &mut State, li: usize, family: &str) {
    let Some(l) = s.scene.layers.get(li) else { return };
    if s.font_picker.preview.is_none() {
        s.font_picker.preview = Some((l.id.clone(), l.font.clone(), l.rich_html.clone()));
    }
    if l.font.to_string() != family {
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        l.font = Wtf8::from(family);
        // Every letter shown in it, a text styled letter by letter too.
        crate::richtext::whole_changed(l, &[Setting::Family]);
        s.changes += 1;
    }
}

/// The layer back in its own family (endFontPreview).
fn end_preview(s: &mut State) {
    let Some((id, font, html)) = s.font_picker.preview.take() else { return };
    if let Some(l) = s.scene.layers.iter_mut().find(|l| l.id == id) {
        if l.font != font || l.rich_html != html {
            let l = Arc::make_mut(l);
            l.font = font;
            l.rich_html = html;
            s.changes += 1;
        }
    }
}

/// After every panel is drawn: a list whose field was not is closed.
pub fn frame_end(ctx: &egui::Context, s: &mut State) {
    if s.font_picker.open && s.font_picker.drawn != ctx.cumulative_pass_nr() {
        close(s);
    }
    if !s.font_picker.open && s.font_picker.preview.is_some() {
        end_preview(s);
    }
}

/// The list under (or over) the field; the family clicked, if one was.
fn list(ctx: &egui::Context, id: egui::Id, s: &mut State, catalog: &Catalog, rows: &[Item], field: Rect) -> Option<String> {
    let screen = ctx.content_rect();
    let width = field.width().max(380.0).min(screen.width() - 8.0);
    let height = 460.0f32.min(screen.height() - 120.0).max(160.0);
    let mut at = Pos2::new(field.left().clamp(screen.left(), (screen.right() - width).max(screen.left())), field.bottom() + 4.0);
    if at.y + height > screen.bottom() {
        at.y = (field.top() - height - 4.0).max(screen.top());
    }
    let scale = ctx.pixels_per_point();
    let made = fonts::made();
    let mut picked = None;
    let mut missing = false;
    let area = egui::Area::new(id.with("list")).order(Order::Foreground).fixed_pos(at).show(ctx, |ui| {
        egui::Frame::new().fill(hex(0x222222)).stroke(Stroke::new(1.0, theme::HIGHLIGHT())).corner_radius(4).inner_margin(6).show(ui, |ui| {
            ui.set_width(width - 14.0);
            ui.set_height(height - 14.0);
            // The groups to show: the favourites, all, or one script.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (label, group) in [("\u{2605}", -2), ("All", -1), ("\u{65E5}\u{672C}\u{8A9E}", 0), ("\u{4E2D}\u{6587}", 1), ("\u{D55C}\u{AD6D}\u{C5B4}", 2)] {
                    let on = s.font_picker.group == group;
                    let mut text = RichText::new(label).color(if on { theme::HIGHLIGHT() } else { hex(0x8A8A8A) });
                    if on {
                        text = text.strong();
                    }
                    let button = egui::Button::new(text).fill(if on { hex(0x282828) } else { Color32::TRANSPARENT }).stroke(Stroke::NONE);
                    if ui.add(button).clicked() && !on {
                        s.font_picker.group = group;
                        s.font_picker.reveal = Some(true);
                    }
                }
            });
            ui.add_space(4.0);
            let list_rect = ui.available_rect_before_wrap();
            ui.painter().rect_filled(list_rect, 0.0, hex(0x20222C));
            ui.spacing_mut().item_spacing.y = 0.0;
            let view = ui.available_height();
            let mut scroll = egui::ScrollArea::vertical().id_salt(id.with("rows")).auto_shrink([false, false]);
            if let Some(middle) = s.font_picker.reveal.take() {
                if let Some(at) = s.font_picker.current.and_then(|c| rows.iter().position(|r| *r == Item::Family(c))) {
                    let top = at as f32 * ROW;
                    let offset = if middle {
                        top - (view - ROW) / 2.0
                    } else if top < s.font_picker.offset {
                        top
                    } else if top + ROW > s.font_picker.offset + view {
                        top + ROW - view
                    } else {
                        s.font_picker.offset
                    };
                    scroll = scroll.vertical_scroll_offset(offset.max(0.0));
                } else if middle {
                    scroll = scroll.vertical_scroll_offset(0.0);
                }
            }
            let output = scroll.show_rows(ui, ROW, rows.len(), |ui, range| {
                for item in &rows[range] {
                    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW), Sense::click());
                    let painter = ui.painter();
                    let f = match *item {
                        Item::Heading => {
                            painter.text(rect.left_center() + Vec2::new(8.0, 0.0), Align2::LEFT_CENTER, "\u{2605}  Favorites", FontId::proportional(13.0), theme::HIGHLIGHT());
                            continue;
                        }
                        Item::Family(f) => f,
                    };
                    let family = &catalog.families[f];
                    if response.hovered() && ctx.input(|i| i.pointer.delta() != Vec2::ZERO) {
                        // The pointer puts the list on the family under it.
                        s.font_picker.current = Some(f);
                    }
                    let current = s.font_picker.current == Some(f);
                    if current {
                        painter.rect_filled(rect.shrink2(Vec2::new(2.0, 1.0)), 4.0, hex(0x0D1F1A));
                    } else if response.hovered() {
                        painter.rect_filled(rect.shrink2(Vec2::new(2.0, 1.0)), 4.0, hex(0x363845));
                    }
                    let colour = if current { hex(0x5AE8C0) } else { theme::TEXT() };
                    let inner = rect.shrink2(Vec2::new(8.0, 0.0));
                    // The pictures of the row, made on the card once drawn.
                    let drawn = s.font_picker.pictures.get(&f).is_some_and(|p| p.scale == scale);
                    if !drawn {
                        match fonts::row(&family.name, scale) {
                            Some(row) => {
                                let texture = |what: &str, p: &Option<fonts::Picture>| {
                                    p.as_ref().map(|p| {
                                        let pixels = p.alpha.iter().map(|&a| Color32::from_white_alpha(a)).collect();
                                        let image = egui::ColorImage::new([p.width, p.height], pixels);
                                        let handle = ctx.load_texture(format!("font {what} {}", family.name), image, egui::TextureOptions::LINEAR);
                                        (handle, Vec2::new(p.width as f32, p.height as f32) / scale)
                                    })
                                };
                                let pictures = Pictures { scale, name: texture("name", &row.name), sample: texture("sample", &row.sample) };
                                s.font_picker.pictures.insert(f, pictures);
                            }
                            None => missing = true,
                        }
                    }
                    let pictures = s.font_picker.pictures.get(&f).filter(|p| p.scale == scale);
                    // The sample at the right, at most half the row; the
                    // name in what is left.
                    let mut sample_width = 0.0;
                    if let Some((texture, size)) = pictures.and_then(|p| p.sample.as_ref()) {
                        sample_width = size.x.min(inner.width() / 2.0);
                        let area = Rect::from_min_max(Pos2::new(inner.right() - sample_width, rect.top()), Pos2::new(inner.right(), rect.bottom()));
                        let place = Rect::from_min_size(Pos2::new(inner.right() - size.x.min(sample_width), rect.center().y - size.y / 2.0), *size);
                        painter.with_clip_rect(area.intersect(painter.clip_rect())).image(texture.id(), place, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), colour.gamma_multiply(150.0 / 255.0));
                    } else if pictures.is_none() && !family.sample.is_empty() {
                        sample_width = (inner.width() / 2.0).min(90.0);
                    }
                    let name_area = Rect::from_min_max(inner.min, Pos2::new((inner.right() - sample_width - 10.0).max(inner.left()), inner.bottom()));
                    let clip = name_area.intersect(painter.clip_rect());
                    match pictures.and_then(|p| p.name.as_ref()) {
                        Some((texture, size)) => {
                            let place = Rect::from_min_size(Pos2::new(name_area.left(), rect.center().y - size.y / 2.0), *size);
                            painter.with_clip_rect(clip).image(texture.id(), place, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), colour);
                        }
                        None => {
                            painter.with_clip_rect(clip).text(name_area.left_center(), Align2::LEFT_CENTER, &family.name, FontId::proportional(13.0), colour);
                        }
                    }
                    if response.clicked() {
                        picked = Some(family.name.clone());
                    }
                    // Favourites, from a row's own menu.
                    let favourite = s.font_picker.favourites.contains(&family.name);
                    response.held_menu(|ui| {
                        if ui.button(if favourite { "Remove from Favorites" } else { "Add to Favorites" }).clicked() {
                            if favourite {
                                s.font_picker.favourites.remove(&family.name);
                            } else {
                                s.font_picker.favourites.insert(family.name.clone());
                            }
                            ui.close();
                        }
                    });
                }
            });
            s.font_picker.offset = output.state.clamped_offset().y;
            s.font_picker.shown = output.inner_rect.height();
        });
    });
    s.font_picker.popup = area.response.rect;
    if missing || fonts::made() != made {
        ctx.request_repaint_after(Duration::from_millis(40));
    }
    picked
}

/// The Font Style of text layer `li` in `at`: the faces its family comes in.
pub fn style_field(ui: &mut egui::Ui, s: &mut State, li: usize, at: egui::Rect) {
    let l = s.scene.layers[li].clone();
    let styles: Vec<Style> = fonts::catalog().map(|c| c.styles(&l.font.to_str()).to_vec()).unwrap_or_default();
    let own = l.font_style.to_string();
    let chosen = chosen_style(&styles, &own, l.bold);
    let mut names: Vec<String> = styles.iter().map(|s| s.name.clone()).collect();
    let mut current = chosen.unwrap_or_else(|| {
        // Not one of the faces read: shown by its own name, or Bold/Regular.
        names.push(if own.is_empty() { (if l.bold { "Bold" } else { "Regular" }).to_owned() } else { own.clone() });
        names.len() - 1
    });
    let e = params::combo_look(ui, at, ("font style", li), &mut current, &names, &[], params::ComboLook::CHARACTER, "Font Style: the faces this font comes in, as its maker drew them");
    if let (true, Some(style)) = (e.changed, styles.get(current)) {
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.font_style = Wtf8::from(style.name.as_str());
            l.bold = style.weight >= 600;
            crate::richtext::whole_changed(l, &[Setting::Weight, Setting::Italic]);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_render::fonts::{Family, Group};

    fn family(name: &str) -> Family {
        Family { name: name.to_owned(), names: vec![name.to_owned()], styles: Vec::new(), sample: "", latin: true }
    }

    #[test]
    fn rows_listed_as_buildlist_does() {
        let catalog = Catalog {
            families: vec![family("Arial"), family("Meiryo"), family("Yu Gothic")],
            groups: vec![
                Group { title: "Japanese", sample: "", families: vec![1, 2] },
                Group { title: "Chinese", sample: "", families: vec![] },
                Group { title: "Latin", sample: "", families: vec![0] },
            ],
        };
        let none = BTreeSet::new();
        // The field showing the layer's own family searches for nothing.
        assert_eq!(items(&catalog, "Arial", "arial", -1, &none), vec![Item::Family(1), Item::Family(2), Item::Family(0)]);
        assert_eq!(items(&catalog, "go", "Arial", -1, &none), vec![Item::Family(2)]);
        assert_eq!(items(&catalog, "", "Arial", 0, &none), vec![Item::Family(1), Item::Family(2)]);
        let favourites: BTreeSet<String> = ["Yu Gothic".to_owned(), "Arial".to_owned()].into();
        assert_eq!(
            items(&catalog, "", "", -1, &favourites),
            vec![Item::Heading, Item::Family(0), Item::Family(2), Item::Family(1), Item::Family(2), Item::Family(0)]
        );
        assert_eq!(items(&catalog, "", "", -2, &favourites), vec![Item::Family(0), Item::Family(2)]);
        // The face: by name, else the upright one nearest the weight asked.
        let styles = vec![
            Style { name: "Regular".into(), weight: 400, italic: false },
            Style { name: "Italic".into(), weight: 400, italic: true },
            Style { name: "Bold".into(), weight: 700, italic: false },
        ];
        assert_eq!(chosen_style(&styles, "Italic", false), Some(1));
        assert_eq!(chosen_style(&styles, "", true), Some(2));
        assert_eq!(chosen_style(&styles, "Light", false), Some(0));
        assert_eq!(chosen_style(&[], "", false), None);
    }
}
