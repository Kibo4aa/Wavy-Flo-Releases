//! ScriptUI's windows and controls (script_host.cpp's widgets), kept as a
//! tree of what each control is and holds. The editor draws them (and
//! hands their events back); here they are what a script sets and reads.

use std::collections::BTreeMap;

use wavy_core::project::{Color, Wtf8};

use crate::value::{color_from, color_list, V};

/// One window or control.
#[derive(Clone, Debug)]
pub struct Control {
    pub kind: String,
    pub parent: i32,
    /// Its ScriptUI name (QObject::objectName).
    pub name: String,
    /// A window's title, a panel's, a button's or a label's text, an edit's text.
    pub text: String,
    pub multiline: bool,
    pub readonly: bool,
    pub password: bool,
    pub checked: bool,
    /// A slider's, scroll bar's or progress bar's place, 0 to 1000.
    pub position: i32,
    /// Its range (0 to 100 to begin with).
    pub minimum: f64,
    pub maximum: f64,
    /// wavy.ui's number box.
    pub number: f64,
    pub number_min: f64,
    pub number_max: f64,
    pub step: f64,
    pub decimals: i32,
    /// wavy.ui's colour swatch.
    pub color: Color,
    /// A drop-down list's or list box's items ("-" a separator).
    pub items: Vec<String>,
    /// A drop-down's item (-1 none), a list box's rows, a tabbed panel's page.
    pub selection: Vec<i32>,
    pub enabled: bool,
    /// Hidden on purpose (setVisible(false)).
    pub hidden: bool,
    /// A window shown.
    pub shown: bool,
    pub help_tip: String,
    pub orientation: String,
    pub align_h: String,
    pub align_v: String,
    pub own_h: String,
    pub own_v: String,
    /// Laid at bounds of its own, outside its parent's layout.
    pub placed: bool,
    pub spacing: i32,
    pub margins: [i32; 4],
    pub minimum_size: [i32; 2],
    pub maximum_size: [i32; 2],
    pub size: [i32; 2],
    pub location: [i32; 2],
    pub characters: i32,
    pub justify: String,
    pub image: String,
    /// wavy.image's picture shown (its id).
    pub picture: i32,
    pub foreground: Option<Color>,
    pub background: Option<Color>,
    pub font_family: String,
    pub font_size: f64,
    pub bold: bool,
    pub italic: bool,
    /// A dialog's, set by close().
    pub result: i32,
    /// A dialog closed by close() other than with 2 (QDialog::Accepted).
    pub accepted: bool,
    /// A docked panel the editor gave.
    pub external: bool,
    /// ... made for the script (wavy.ui.panel): goes with it.
    pub dock: bool,
    /// Whether the widget is still there (a closed palette is gone).
    pub alive: bool,
    /// Asked to take the keyboard.
    pub active: bool,
}

impl Control {
    fn new(kind: &str, parent: i32) -> Control {
        Control {
            kind: kind.to_string(),
            parent,
            name: String::new(),
            text: String::new(),
            multiline: false,
            readonly: false,
            password: false,
            checked: false,
            position: 0,
            minimum: 0.0,
            maximum: 100.0,
            number: 0.0,
            number_min: -1e9,
            number_max: 1e9,
            step: 1.0,
            decimals: 2,
            color: Color::WHITE,
            items: Vec::new(),
            selection: Vec::new(),
            enabled: true,
            hidden: false,
            shown: false,
            help_tip: String::new(),
            orientation: String::new(),
            align_h: "center".into(),
            align_v: "top".into(),
            own_h: String::new(),
            own_v: String::new(),
            placed: false,
            spacing: 10,
            margins: [10; 4],
            minimum_size: [0, 0],
            maximum_size: [0, 0],
            size: [0, 0],
            location: [0, 0],
            characters: 0,
            justify: String::new(),
            image: String::new(),
            picture: 0,
            foreground: None,
            background: None,
            font_family: String::new(),
            font_size: 0.0,
            bold: false,
            italic: false,
            result: 0,
            accepted: false,
            external: false,
            dock: false,
            alive: true,
            active: false,
        }
    }

    pub fn is_window(&self) -> bool {
        matches!(self.kind.as_str(), "window" | "dialog" | "palette")
    }

    pub fn is_container(&self) -> bool {
        self.is_window() || matches!(self.kind.as_str(), "panel" | "group" | "tab")
    }

    /// A button that can be clicked (QAbstractButton).
    pub fn is_button(&self) -> bool {
        matches!(self.kind.as_str(), "button" | "iconbutton" | "checkbox" | "radiobutton" | "wfcolor")
    }

    pub fn is_checkable(&self) -> bool {
        matches!(self.kind.as_str(), "checkbox" | "radiobutton")
    }

    fn is_ranged(&self) -> bool {
        matches!(self.kind.as_str(), "slider" | "scrollbar" | "progressbar")
    }

    pub fn value_of_position(&self) -> f64 {
        self.minimum + f64::from(self.position) / 1000.0 * (self.maximum - self.minimum)
    }

    pub fn position_of(&self, value: f64) -> i32 {
        let span = (self.maximum - self.minimum).max(1e-9);
        let v = value.clamp(self.minimum.min(self.maximum), self.maximum.max(self.minimum));
        ((v - self.minimum) / span * 1000.0).round() as i32
    }
}

/// Every window and control of a script, by id.
#[derive(Default)]
pub struct Tree {
    pub controls: BTreeMap<i32, Control>,
    next: i32,
}

/// What a control did, for the script to hear (its __wfUi).
pub type Event = (i32, &'static str);

impl Tree {
    fn take_id(&mut self) -> i32 {
        self.next = self.next.max(1);
        let id = self.next;
        self.next += 1;
        id
    }

    pub fn get(&self, id: i32) -> Option<&Control> {
        self.controls.get(&id).filter(|c| c.alive)
    }

    pub fn alive(&self, id: i32) -> bool {
        self.get(id).is_some()
    }

    /// adoptPanel: a panel the editor gave (or a window of its own), filled
    /// as a ScriptUI Panel.
    pub fn adopt_panel(&mut self, title: &str, dock: bool) -> i32 {
        let id = self.take_id();
        let mut c = Control::new("panel", 0);
        c.orientation = "column".into();
        c.align_h = "fill".into();
        c.external = true;
        c.dock = dock;
        c.margins = [4; 4];
        c.spacing = 4;
        c.text = title.to_string();
        c.shown = true;
        self.controls.insert(id, c);
        id
    }

    /// uiCreate. Err says why it cannot be made.
    pub fn create(&mut self, parent: i32, kind: &str, props: &V) -> Result<i32, String> {
        if parent != 0 && !self.alive(parent) {
            return Err("The window it goes in is gone".into());
        }
        const KINDS: [&str; 24] = [
            "window", "dialog", "palette", "panel", "group", "tab", "tabbedpanel", "button", "iconbutton", "statictext", "edittext", "checkbox",
            "radiobutton", "slider", "scrollbar", "progressbar", "dropdownlist", "listbox", "image", "wfpicture", "wfcolor", "wfnumber", "wfline", "",
        ];
        if kind.is_empty() || !KINDS.contains(&kind) {
            return Err(format!("ScriptUI has no control \"{kind}\" here"));
        }
        let id = self.take_id();
        let mut c = Control::new(kind, parent);
        c.text = props.get("text").map(|v| v.string()).unwrap_or_default();
        c.name = props.get("name").map(|v| v.string()).unwrap_or_default();
        c.multiline = props.flag_or("multiline", false);
        c.readonly = props.flag_or("readonly", false);
        c.password = props.flag_or("password", false) || props.flag_or("noecho", false);
        if c.is_window() || kind == "panel" {
            c.orientation = "column".into();
        } else if kind == "group" || kind == "tab" {
            c.orientation = if kind == "tab" { "column".into() } else { "row".into() };
        }
        if kind == "tabbedpanel" {
            c.selection = vec![-1];
        }
        if kind == "dropdownlist" {
            c.selection = vec![-1];
        }
        if c.is_container() {
            if props.get("orientation").is_some_and(|o| o.string() == "stack") {
                c.orientation = "stack".into();
                c.margins = [0; 4];
            } else {
                if let Some(o) = props.get("orientation") {
                    c.orientation = o.string();
                }
                let margin = if kind == "group" || kind == "tab" { 0 } else { 10 };
                c.margins = [margin; 4];
                c.spacing = 10;
            }
            c.align_h = "center".into();
            c.align_v = if c.orientation == "row" { "center".into() } else { "top".into() };
        }
        if let Some(b) = bounds(props.get("bounds")) {
            c.location = [b[0], b[1]];
            c.size = [b[2] - b[0], b[3] - b[1]];
            c.placed = parent != 0 && self.controls.get(&parent).is_some_and(|p| p.kind != "tabbedpanel");
        }
        if parent != 0 && self.controls.get(&parent).is_some_and(|p| p.kind == "tabbedpanel") {
            let pages = self.children(parent).len() as i32;
            if let Some(p) = self.controls.get_mut(&parent) {
                if p.selection.first().copied().unwrap_or(-1) < 0 && pages == 0 {
                    p.selection = vec![0];
                }
            }
        }
        self.controls.insert(id, c);
        for (key, value) in props.pairs() {
            let key = key.to_str();
            if !matches!(key.as_ref(), "bounds" | "name" | "multiline" | "readonly" | "orientation") {
                self.set(id, &key, value);
            }
        }
        Ok(id)
    }

    /// The controls directly in `id`, in the order they were made.
    pub fn children(&self, id: i32) -> Vec<i32> {
        self.controls.iter().filter(|(_, c)| c.parent == id && c.alive).map(|(&k, _)| k).collect()
    }

    /// uiSet.
    pub fn set(&mut self, id: i32, key: &str, value: &V) {
        if key == "items" {
            let texts: Vec<String> = value.items().iter().map(V::string).collect();
            self.items(id, &texts);
            return;
        }
        let Some(c) = self.controls.get_mut(&id).filter(|c| c.alive) else { return };
        let pair = |v: &V, h: &mut String, vertical: &mut String| match v {
            V::Str(_) => {
                let one = v.string();
                match one.as_str() {
                    "left" | "right" => *h = one,
                    "top" | "bottom" => *vertical = one,
                    _ => {
                        *h = one.clone();
                        *vertical = one;
                    }
                }
            }
            _ => {
                let l = v.items();
                if let Some(first) = l.first() {
                    *h = first.string();
                }
                if let Some(second) = l.get(1) {
                    *vertical = second.string();
                }
            }
        };
        match key {
            "text" => c.text = value.string(),
            "value" if c.kind == "wfcolor" => c.color = color_from(value),
            "value" if c.kind == "wfnumber" => c.number = value.num().clamp(c.number_min, c.number_max),
            "minvalue" if c.kind == "wfnumber" => c.number_min = value.num(),
            "maxvalue" if c.kind == "wfnumber" => c.number_max = value.num(),
            "step" if c.kind == "wfnumber" => c.step = value.num(),
            "decimals" if c.kind == "wfnumber" => c.decimals = value.int().clamp(0, 8),
            "picture" => c.picture = value.int(),
            "value" => {
                if c.is_checkable() {
                    c.checked = value.flag();
                } else if c.is_ranged() {
                    c.position = c.position_of(value.num());
                }
            }
            "minvalue" | "maxvalue" => {
                let keep = c.value_of_position();
                if key == "minvalue" {
                    c.minimum = value.num();
                } else {
                    c.maximum = value.num();
                }
                if c.is_ranged() {
                    c.position = c.position_of(keep);
                }
            }
            "enabled" => c.enabled = value.flag(),
            "visible" => {
                if !c.is_window() {
                    c.hidden = !value.flag();
                }
            }
            "helpTip" => c.help_tip = value.string(),
            "active" => c.active = value.flag(),
            "selection" => match c.kind.as_str() {
                "dropdownlist" => c.selection = vec![if value.is_null() || value.is_undef() { -1 } else { value.int() }],
                "listbox" => {
                    let many: Vec<V> = match value {
                        V::List(items) => items.clone(),
                        other => vec![other.clone()],
                    };
                    let count = c.items.len() as i32;
                    c.selection = many.iter().filter(|v| !v.is_null() && !v.is_undef()).map(V::int).filter(|&i| i >= 0 && i < count).collect();
                    c.selection.sort_unstable();
                    c.selection.dedup();
                }
                "tabbedpanel" => c.selection = vec![value.int()],
                _ => {}
            },
            "orientation" => {
                if c.is_container() && c.orientation != "stack" {
                    c.orientation = if value.string() == "row" { "row".into() } else { "column".into() };
                }
            }
            "alignChildren" => pair(value, &mut c.align_h, &mut c.align_v),
            "alignment" => pair(value, &mut c.own_h, &mut c.own_v),
            "spacing" => c.spacing = value.int(),
            "margins" => {
                let m: Vec<i32> = match value {
                    V::List(items) => items.iter().map(V::int).collect(),
                    other => vec![other.int(); 4],
                };
                if m.len() == 4 {
                    c.margins = [m[0], m[1], m[2], m[3]];
                }
            }
            "preferredSize" | "minimumSize" | "size" => {
                let s = value.items();
                if s.len() >= 2 {
                    let (w, h) = (s[0].int(), s[1].int());
                    if w > 0 {
                        c.minimum_size[0] = w;
                    }
                    if h > 0 {
                        c.minimum_size[1] = h;
                    }
                    if key == "size" && w > 0 && h > 0 {
                        c.size = [w, h];
                    }
                }
            }
            "maximumSize" => {
                let s = value.items();
                if s.len() >= 2 {
                    c.maximum_size = [s[0].int().max(0), s[1].int().max(0)];
                }
            }
            "characters" => c.characters = value.int().max(1),
            "justify" => c.justify = value.string(),
            "image" => c.image = crate::paths::native_path(&value.string()),
            "bounds" => {
                if let Some(b) = bounds(Some(value)) {
                    c.location = [b[0], b[1]];
                    c.size = [b[2] - b[0], b[3] - b[1]];
                }
            }
            "location" => {
                let p = value.items();
                if p.len() == 2 {
                    c.location = [p[0].int(), p[1].int()];
                }
            }
            "foregroundColor" => c.foreground = Some(color_from(value)),
            "backgroundColor" => c.background = Some(color_from(value)),
            "font" => {
                if let Some(family) = value.get("family").map(V::string).filter(|f| !f.is_empty()) {
                    c.font_family = family;
                }
                let size = value.num_or("size", 0.0);
                if size > 0.0 {
                    c.font_size = size;
                }
                let style = value.get("style").map(V::string).unwrap_or_default().to_lowercase();
                c.bold = style.contains("bold");
                c.italic = style.contains("italic");
            }
            _ => {}
        }
    }

    /// uiGet.
    pub fn get_value(&self, id: i32, key: &str) -> V {
        let Some(c) = self.get(id) else { return V::Undef };
        match key {
            "text" => V::from(c.text.as_str()),
            "value" if c.kind == "wfcolor" => color_list(&c.color),
            "value" if c.kind == "wfnumber" => V::Num(c.number),
            "value" if c.is_checkable() => V::Bool(c.checked),
            "value" if c.is_ranged() => V::Num(c.value_of_position()),
            "value" => V::Undef,
            "minvalue" => V::Num(if c.kind == "wfnumber" { c.number_min } else { c.minimum }),
            "maxvalue" => V::Num(if c.kind == "wfnumber" { c.number_max } else { c.maximum }),
            "enabled" => V::Bool(c.enabled),
            "visible" => V::Bool(self.visible(id)),
            "selection" => match c.kind.as_str() {
                "dropdownlist" => match c.selection.first().copied().unwrap_or(-1) {
                    i if i < 0 => V::Undef,
                    i => V::Int(i),
                },
                "listbox" => V::List(c.selection.iter().map(|&i| V::Int(i)).collect()),
                "tabbedpanel" => V::Int(c.selection.first().copied().unwrap_or(-1)),
                _ => V::Undef,
            },
            "size" => V::List(vec![V::Int(c.size[0].max(c.minimum_size[0])), V::Int(c.size[1].max(c.minimum_size[1]))]),
            "bounds" => {
                let (w, h) = (c.size[0].max(c.minimum_size[0]), c.size[1].max(c.minimum_size[1]));
                V::List(vec![V::Int(c.location[0]), V::Int(c.location[1]), V::Int(c.location[0] + w), V::Int(c.location[1] + h)])
            }
            "location" => V::List(vec![V::Int(c.location[0]), V::Int(c.location[1])]),
            "result" => V::Int(c.result),
            _ => V::Undef,
        }
    }

    /// QWidget::isVisible: not hidden, and its window shown.
    pub fn visible(&self, id: i32) -> bool {
        let mut at = id;
        loop {
            let Some(c) = self.get(at) else { return false };
            if c.hidden {
                return false;
            }
            if c.parent == 0 {
                return c.shown || c.external;
            }
            at = c.parent;
        }
    }

    /// uiItems.
    pub fn items(&mut self, id: i32, items: &[String]) {
        let Some(c) = self.controls.get_mut(&id).filter(|c| c.alive) else { return };
        match c.kind.as_str() {
            "dropdownlist" => {
                let keep = c.selection.first().copied().unwrap_or(-1);
                c.items = items.to_vec();
                c.selection = vec![if keep < c.items.len() as i32 { keep } else { -1 }];
            }
            "listbox" => {
                c.items = items.to_vec();
                c.selection.clear();
            }
            _ => {}
        }
    }

    /// uiRemove: the control and what is in it.
    pub fn remove(&mut self, id: i32) {
        let mut going = vec![id];
        let mut i = 0;
        while i < going.len() {
            let here = going[i];
            going.extend(self.controls.iter().filter(|(_, c)| c.parent == here).map(|(&k, _)| k));
            i += 1;
        }
        for k in going {
            self.controls.remove(&k);
        }
    }

    /// A window closed: hidden, and gone unless it is a dialog (which is
    /// kept to be shown again).
    pub fn closed(&mut self, id: i32) {
        let Some(c) = self.controls.get_mut(&id) else { return };
        c.shown = false;
        if c.is_window() && c.kind != "dialog" {
            c.alive = false;
            let inside: Vec<i32> = self.controls.iter().filter(|(_, k)| k.parent == id).map(|(&k, _)| k).collect();
            for k in inside {
                self.closed(k);
                if let Some(child) = self.controls.get_mut(&k) {
                    child.alive = false;
                }
            }
        }
    }

    /// controlIn: the newest control named `control`, or a button showing it.
    pub fn find(&self, control: &str) -> Option<i32> {
        self.controls.iter().rev().find(|(_, c)| c.alive && (c.name == control || (c.is_button() && !c.text.is_empty() && c.text == control))).map(|(&k, _)| k)
    }

    /// A button pressed (QAbstractButton::click): a check box turned, a radio
    /// button chosen (its neighbours let go), and "click" heard.
    pub fn click(&mut self, id: i32) -> Vec<Event> {
        let Some(c) = self.get(id).cloned() else { return Vec::new() };
        if !c.is_button() || !c.enabled {
            return Vec::new();
        }
        if c.kind == "checkbox" {
            if let Some(k) = self.controls.get_mut(&id) {
                k.checked = !k.checked;
            }
        } else if c.kind == "radiobutton" {
            for k in self.children(c.parent) {
                if let Some(other) = self.controls.get_mut(&k) {
                    if other.kind == "radiobutton" {
                        other.checked = k == id;
                    }
                }
            }
        }
        vec![(id, "click")]
    }

    /// setControlValue: a slider moved, an edit typed in, a drop-down's item
    /// chosen, a check box set -- what it would say.
    pub fn set_by_person(&mut self, id: i32, value: &V) -> Option<Vec<Event>> {
        let c = self.get(id)?.clone();
        match c.kind.as_str() {
            "slider" | "scrollbar" => {
                let before = c.position;
                let k = self.controls.get_mut(&id)?;
                k.position = ((value.num() - k.minimum) / (k.maximum - k.minimum).max(1e-9) * 1000.0).round().clamp(0.0, 1000.0) as i32;
                let mut events = Vec::new();
                if k.position != before {
                    events.push((id, "changing"));
                    events.push((id, "change"));
                }
                events.push((id, "change"));
                Some(events)
            }
            "edittext" => {
                self.controls.get_mut(&id)?.text = value.string();
                Some(vec![(id, "change")])
            }
            "dropdownlist" => {
                let k = self.controls.get_mut(&id)?;
                let i = value.int();
                k.selection = vec![if i >= 0 && i < k.items.len() as i32 { i } else { -1 }];
                Some(vec![(id, "change")])
            }
            "checkbox" | "radiobutton" => {
                if c.checked != value.flag() {
                    Some(self.click(id))
                } else {
                    Some(Vec::new())
                }
            }
            _ => None,
        }
    }

    /// A control's name or text, for the editor to tell it apart.
    pub fn label(&self, id: i32) -> Wtf8 {
        self.get(id).map(|c| Wtf8::from(if c.name.is_empty() { c.text.as_str() } else { c.name.as_str() })).unwrap_or_default()
    }
}

fn bounds(v: Option<&V>) -> Option<[i32; 4]> {
    let b = v?.items();
    (b.len() == 4).then(|| [b[0].int(), b[1].int(), b[2].int(), b[3].int()])
}
