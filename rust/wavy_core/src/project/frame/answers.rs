//! What the project answers an expression beyond its plain values
//! (expressions.cpp's `member`, `callMethod` and the functions that read the
//! project): markers, masks and paths, the keys of a property, a layer's box
//! and colour, points between a layer and the Main, and data files.

use super::*;
use crate::project::data;
use crate::project::services::{self, Outline, Sample};
use crate::project::value::Json;

/// Its text, the fewest the message needs.
fn say(text: &str) -> Vec<u16> {
    words(text)
}

fn quoted(before: &str, name: &[u16], after: &str) -> Vec<u16> {
    [&words(before)[..], name, &words(after)[..]].concat()
}

fn number_of(v: &Value) -> Option<f64> {
    match v.kind {
        eval::NUMBER => Some(v.n),
        eval::ARRAY if v.size > 0 => Some(v.a[0]),
        _ => None,
    }
}

fn truthy(v: &Value, program: &crate::expr::Program) -> bool {
    match v.kind {
        eval::NUMBER => v.n != 0.0 && !v.n.is_nan(),
        eval::TEXT => !v.text(program).is_empty(),
        eval::UNDEFINED => false,
        _ => true,
    }
}

/// A marker as an expression reads it: the Main's, or a layer's own.
struct Mark {
    frame: f64,
    label: Vec<u16>,
    beat: bool,
    duration: f64,
}

/// A layer's own markers, counted from where its source begins (readLayerMarkers).
fn layer_markers(l: &Layer) -> Vec<Mark> {
    let Some(list) = l.extra.get("markers").and_then(|v| v.as_array()) else { return Vec::new() };
    if list.len() > 20000 {
        return Vec::new();
    }
    let mut out: Vec<Mark> = Vec::new();
    for v in list {
        let Some(j) = v.as_object() else { continue };
        let frame = j.get("frame").map_or(f64::NAN, |f| f.to_double(f64::NAN));
        if !frame.is_finite() || frame.abs() > 1e7 {
            continue;
        }
        let mut label = j.text("label").utf16();
        label.truncate(200);
        let length = j.get("duration").map_or(0.0, |d| d.to_double(0.0));
        out.push(Mark {
            frame,
            label,
            beat: j.get("beat").is_some_and(|b| b.to_bool(false)),
            duration: if length.is_finite() { length.clamp(0.0, 1e7) } else { 0.0 },
        });
    }
    out.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
    out
}

impl Run<'_, '_> {
    fn scene(&self) -> &Scene {
        self.f.scene
    }

    fn index_of(&self, reference: i32) -> Result<usize, Vec<u16>> {
        self.layer_for(reference).ok_or_else(|| say("that layer is no longer there"))
    }

    /// essentialProperty("Name"): the value of the control of that name, as
    /// the instance shows it now -- its own, or its template's at the
    /// template's matching frame: a number, a point, a colour or words.
    fn essential_property(&mut self, layer: i32, args: &[Value]) -> Result<Value, Vec<u16>> {
        use crate::essential;
        let li = self.index_of(layer)?;
        let Some(wanted) = self.arg_text(args, 0) else { return Err(say("essentialProperty() needs the name of a control")) };
        let wanted = String::from_utf16_lossy(&wanted);
        let scene = self.f.scene;
        let l = self.f.layer(li);
        let (template, instance) = if essential::is_instance(l) {
            (essential::template_index(scene, li).ok_or_else(|| say("its template is no longer there"))?, Some(li))
        } else if l.kind == "group" {
            (li, None)
        } else {
            return Err(say("only a group (a pre-comp) or an instance of one has Essential Properties"));
        };
        let controls = essential::controls(&scene.layers[template]);
        let found = controls.iter().find(|o| essential::shows_value(o) && essential::control_name(scene, o).eq_ignore_ascii_case(wanted.trim()));
        let Some(o) = found else { return Err(say(&format!("there is no Essential Property named \"{wanted}\""))) };
        let control = essential::control_id(o);
        let child = scene.layers.iter().position(|c| c.id == o.text("layer")).ok_or_else(|| say("its layer is no longer there"))?;
        let own = instance.filter(|&i| essential::is_own(&scene.layers[i], &control));
        // The template's frame the instance's shows.
        let shift = instance.map_or(0.0, |i| essential::offset(&scene.layers[i], &scene.layers[template], scene.fps));
        let colour = |name: &crate::project::Wtf8| {
            let c = crate::project::Color::from_name(&name.utf16());
            let [r, g, b, a] = c.rgba_f();
            Value::array(&[f64::from(r), f64::from(g), f64::from(b), f64::from(a)])
        };
        match essential::kind(o) {
            essential::Kind::Text => {
                let words = match own.and_then(|i| essential::own_value(&scene.layers[i], &control)) {
                    Some(Json::String(w)) => w,
                    _ => scene.layers[child].text.clone(),
                };
                return Ok(Value::text_of(&words.utf16()));
            }
            essential::Kind::Media => {
                let file = match own.and_then(|i| essential::own_value(&scene.layers[i], &control)) {
                    Some(Json::String(f)) => f,
                    _ => scene.layers[child].path.clone(),
                };
                return Ok(Value::text_of(&file.utf16()));
            }
            essential::Kind::Color => {
                return Ok(match own.and_then(|i| essential::own_value(&scene.layers[i], &control)) {
                    Some(Json::String(name)) => colour(&name),
                    _ => colour(&crate::project::Wtf8::from(scene.layers[child].color.name_argb().as_str())),
                });
            }
            _ => {}
        }
        // An effect's colour: its own, else as the layer keeps it.
        if essential::kind(o) == essential::Kind::Effect {
            if let Some(Json::String(name)) = own.and_then(|i| essential::own_value(&scene.layers[i], &control)) {
                return Ok(colour(&name));
            }
            let kept = scene.layers[child].surface_effects.get(&o.text("effect").to_string()).and_then(Json::as_object).and_then(|e| e.get(&o.text("key").to_string())).cloned();
            if let Some(Json::String(name)) = kept {
                if crate::project::Color::from_name(&name.utf16()).valid {
                    return Ok(colour(&name));
                }
            }
        }
        let mut values = Vec::new();
        for named in essential::targets(o) {
            let v = match own {
                Some(i) => match scene.layers[i].find_extra(&essential::curve_id(&control, &named)) {
                    Some(c) => self.f.value(i, c as i32, self.comp_frame - scene.layers[i].begins()),
                    None => 0.0,
                },
                None => match essential::property_at(&scene.layers[child], &named) {
                    Some(p) => self.f.value(child, p as i32, self.comp_frame - shift - scene.layers[child].begins()),
                    // An effect's setting kept as it is.
                    None => {
                        let effect = scene.layers[child].surface_effects.get(&o.text("effect").to_string()).and_then(Json::as_object);
                        effect.and_then(|e| e.get(&o.text("key").to_string())).map_or(0.0, |v| match v {
                            Json::Bool(b) => f64::from(u8::from(*b)),
                            other => other.to_double(0.0),
                        })
                    }
                },
            };
            values.push(v);
        }
        Ok(match values.len() {
            0 => Value::number(0.0),
            1 => Value::number(values[0]),
            _ => Value::array(&values),
        })
    }

    /// The text of an argument, when it is one.
    fn arg_text(&self, args: &[Value], i: usize) -> Option<Vec<u16>> {
        args.get(i).filter(|v| v.kind == eval::TEXT).map(|v| v.text(self.program).to_vec())
    }

    /// The Main's frame an argument's time (in seconds) names, else now.
    fn frame_at(&self, args: &[Value], i: usize) -> f64 {
        let seconds = args.get(i).and_then(number_of).unwrap_or(self.comp_frame / self.fps);
        seconds * self.fps
    }

    // ---- markers -----------------------------------------------------------

    /// The markers a Markers value stands for, and the Main's frame they count from.
    fn markers(&self, object: &Value) -> Result<(Vec<Mark>, f64), Vec<u16>> {
        if object.layer == -3 {
            let list = self.scene().markers.iter().map(|m| Mark { frame: m.frame, label: m.label.utf16(), beat: m.beat, duration: m.duration }).collect();
            return Ok((list, 0.0));
        }
        let li = self.layer_for(object.layer).ok_or_else(|| say("those markers are no longer there"))?;
        let l = self.f.layer(li);
        let offset = l.begins() - l.source_offset_ms * f64::from(lround(self.fps).max(1)) / 1000.0;
        Ok((layer_markers(l), offset))
    }

    fn marker_key(&self, m: &Mark, offset: f64, index: usize) -> Value {
        let mut k = Value::of(eval::MARKER_KEY, -1);
        k.n = (offset + m.frame) / self.fps;
        k.text = Str::Owned(Rc::from(&m.label[..]));
        k.slot_count = index as i32 + 1;
        k.a[0] = if m.beat { 1.0 } else { 0.0 };
        k.a[1] = m.duration / self.fps;
        k
    }

    fn marker_method(&self, object: &Value, nearest: bool, args: &[Value]) -> Result<Value, Vec<u16>> {
        let (markers, offset) = self.markers(object)?;
        if !nearest {
            if args.is_empty() {
                return Err(say("key() needs a number or a marker's name"));
            }
            if let Some(name) = self.arg_text(args, 0) {
                return match markers.iter().position(|m| m.label == name) {
                    Some(i) => Ok(self.marker_key(&markers[i], offset, i)),
                    None => Err(quoted("there is no marker named \"", &name, "\"")),
                };
            }
            let number = number_of(&args[0]).ok_or_else(|| say("key() needs a number or a marker's name"))?;
            let i = lround(number).wrapping_sub(1);
            if i < 0 || i as usize >= markers.len() {
                return Err(say(&format!("there is no marker {}", i.wrapping_add(1))));
            }
            return Ok(self.marker_key(&markers[i as usize], offset, i as usize));
        }
        if markers.is_empty() {
            return Err(say("there are no markers to be nearest to"));
        }
        let mut seconds = self.comp_frame / self.fps;
        if let Some(a) = args.first() {
            seconds = number_of(a).ok_or_else(|| say("nearestKey() needs a time"))?;
        }
        let away = |i: usize| ((offset + markers[i].frame) / self.fps - seconds).abs();
        let mut best = 0;
        for i in 1..markers.len() {
            if away(i) < away(best) {
                best = i;
            }
        }
        Ok(self.marker_key(&markers[best], offset, best))
    }

    // ---- keys --------------------------------------------------------------

    /// A property's keyframes as an expression counts them: every layer frame
    /// where one of its parts is keyed, in order, each frame once.
    pub(super) fn key_frames(&self, reference: &Value) -> Vec<f64> {
        let mut frames: Vec<f64> = Vec::new();
        let mut take = |p: &Property| frames.extend(p.keys.keys().iter().map(|k| k.frame));
        if reference.kind == eval::SELF_PROP {
            let Some(own) = self.property else { return Vec::new() };
            match self.owner {
                Some(o) if self.dimension >= 0 => {
                    let owner = self.f.layer(o);
                    for d in 0..self.group_size as usize {
                        let slot = self.group[d];
                        take(if slot == self.slot { own } else { &owner.p[slot as usize] });
                    }
                }
                _ => take(own),
            }
        } else if reference.kind == eval::PROP_REF {
            let Some(li) = self.layer_for(reference.layer) else { return Vec::new() };
            let l = self.f.layer(li);
            for d in 0..reference.slot_count.clamp(1, 4) as usize {
                if let Some(p) = l.at(reference.parts[d].max(0) as usize) {
                    take(p);
                }
            }
        }
        frames.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        frames.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        frames
    }

    /// key(n) and nearestKey(t): the key's time in seconds, its value as keyed
    /// (before any expression), its number counted from 1.
    fn property_key(&mut self, reference: &Value, args: &[Value], nearest: bool) -> Result<Value, Vec<u16>> {
        let name = if nearest { "nearestKey" } else { "key" };
        if reference.kind == eval::SELF_PROP && self.property.is_none() {
            return Err(say("Source Text has no keyframes to ask for"));
        }
        let frames = self.key_frames(reference);
        if frames.is_empty() {
            return Err(say(&format!("{name}(): the property has no keyframes")));
        }
        let li = if reference.kind == eval::SELF_PROP { self.owner } else { self.layer_for(reference.layer) };
        let start = li.map_or(0.0, |i| self.f.layer(i).begins());
        let mut i: usize = 0;
        if nearest {
            let mut seconds = self.comp_frame / self.fps;
            if let Some(a) = args.first() {
                seconds = number_of(a).ok_or_else(|| say("nearestKey() needs a time"))?;
            }
            let at = seconds * self.fps - start;
            for k in 1..frames.len() {
                if (frames[k] - at).abs() < (frames[i] - at).abs() {
                    i = k;
                }
            }
        } else {
            let number = args.first().and_then(number_of).ok_or_else(|| say("key() needs a number, counted from 1"))?;
            let asked = lround(number).wrapping_sub(1);
            if asked < 0 || asked as usize >= frames.len() {
                return Err(say(&format!("there is no key {}: the property has {}", asked.wrapping_add(1), frames.len())));
            }
            i = asked as usize;
        }
        let frame = frames[i];
        let mut v = Value::default();
        if reference.kind == eval::SELF_PROP {
            v = self.own_value(frame);
        } else if let Some(li) = li {
            let l = self.f.layer(li);
            let keyed = |part: i32| l.at(part.max(0) as usize).map_or(0.0, |p| p.keyed_at(frame));
            if reference.slot_count <= 1 {
                v = Value::number(shown(reference.parts[0], keyed(reference.parts[0])));
            } else {
                v = Value { kind: eval::ARRAY, size: reference.slot_count.min(4), ..Value::default() };
                for d in 0..v.size as usize {
                    let slot = reference.parts[d];
                    v.a[d] = shown(slot, keyed(slot));
                }
            }
        }
        let mut k = Value::of(eval::PROP_KEY, -1);
        k.n = (frame + start) / self.fps;
        k.slot_count = i as i32 + 1;
        if v.kind == eval::ARRAY {
            k.a = v.a;
            k.size = v.size;
        } else {
            k.a[0] = v.n;
            k.size = 1;
            k.parts[0] = 1; // a lone number, not an array of one
        }
        Ok(k)
    }

    // ---- masks and paths ---------------------------------------------------

    fn mask_name(mask: &Json, i: usize) -> Vec<u16> {
        match mask.as_object().and_then(|m| m.get("name")) {
            Some(Json::String(s)) => s.utf16(),
            _ => words(&format!("Mask {}", i + 1)),
        }
    }

    /// One of a layer's masks, by its name or its number from 1.
    fn mask_of(&self, layer: i32, args: &[Value]) -> Result<Value, Vec<u16>> {
        let li = self.layer_for(layer).ok_or_else(|| say("there is no layer to ask for a mask"))?;
        let l = self.f.layer(li);
        if args.is_empty() {
            return Err(say("mask() needs the name of a mask or its number"));
        }
        let mut r = Value::of(eval::MASK_REF, layer);
        if let Some(name) = self.arg_text(args, 0) {
            return match l.masks.iter().enumerate().position(|(i, m)| Self::mask_name(m, i) == name) {
                Some(i) => {
                    r.slot_count = i as i32;
                    Ok(r)
                }
                None => Err(quoted("the layer has no mask named \"", &name, "\"")),
            };
        }
        let number = number_of(&args[0]).ok_or_else(|| say("mask() needs the name of a mask or its number"))?;
        let chosen = lround(number);
        if chosen < 1 || chosen as usize > l.masks.len() {
            return Err(say(&format!("the layer has no mask {chosen}: it has {}", l.masks.len())));
        }
        r.slot_count = chosen - 1;
        Ok(r)
    }

    fn mask_member(&mut self, object: &Value, name: &[u16]) -> Result<Option<Value>, Vec<u16>> {
        let gone = || say("that mask is no longer there");
        let li = self.layer_for(object.layer).ok_or_else(gone)?;
        let l = self.f.layer(li);
        if object.slot_count < 0 || object.slot_count as usize >= l.masks.len() {
            return Err(gone());
        }
        let at = object.slot_count as usize;
        if same(name, "maskPath") {
            let mut p = object.clone();
            p.kind = eval::PATH_REF;
            return Ok(Some(p));
        }
        let mask = l.masks[at].as_object().cloned().unwrap_or_default();
        let t = self.comp_frame - l.begins();
        let curve = |what: &str| l.find_extra(&Wtf8::from(format!("Mask/{at}/{what}").as_str()));
        let number = |key: &str, fallback: f64| mask.get(key).map_or(fallback, |v| v.to_double(fallback));
        for (member, what, scale, fallback) in [("maskFeather", "feather", 1.0, 0.0), ("maskOpacity", "opacity", 100.0, 100.0), ("maskExpansion", "expansion", 1.0, 0.0)] {
            if same(name, member) {
                return Ok(Some(Value::number(match curve(what) {
                    Some(c) => self.f.value(li, c as i32, t) * scale,
                    None => number(what, fallback),
                })));
            }
        }
        if same(name, "name") {
            return Ok(Some(Value::text_of(&Self::mask_name(&l.masks[at], at))));
        }
        if same(name, "invert") || same(name, "inverted") {
            return Ok(Some(Value::number(if mask.get("inverted").is_some_and(|v| v.to_bool(false)) { 1.0 } else { 0.0 })));
        }
        Ok(None)
    }

    /// The outline a PATH_REF or PATH_LIST names at a Main frame.
    fn outline(&self, reference: &Value, comp_frame: f64) -> Result<Outline, Vec<u16>> {
        let li = self.index_of(reference.layer)?;
        let l = self.f.layer(li);
        let t = comp_frame - l.begins();
        let mask = if reference.slot_count >= 0 {
            if reference.slot_count as usize >= l.masks.len() {
                return Err(say("that mask is no longer there"));
            }
            Some(reference.slot_count as usize)
        } else {
            None
        };
        match services::services() {
            Some(s) => s.outline(self.f, li, mask, t).map_err(|why| say(&why)),
            None => Err(say("paths are known only where the picture is drawn")),
        }
    }

    fn path_method(&mut self, object: &Value, name: &[u16], args: &[Value]) -> Option<Result<Value, Vec<u16>>> {
        let listed = if same(name, "points") {
            Some(0)
        } else if same(name, "inTangents") {
            Some(1)
        } else if same(name, "outTangents") {
            Some(2)
        } else {
            None
        };
        if let Some(size) = listed {
            let mut list = object.clone();
            list.kind = eval::PATH_LIST;
            list.size = size;
            list.n = self.frame_at(args, 0);
            return Some(self.outline(&list, list.n).map(|_| list));
        }
        if same(name, "isClosed") {
            return Some(self.outline(object, self.comp_frame).map(|v| Value::number(if v.closed { 1.0 } else { 0.0 })));
        }
        if same(name, "pointOnPath") || same(name, "tangentOnPath") || same(name, "normalOnPath") {
            let mut share = 0.5;
            if let Some(a) = args.first() {
                let Some(v) = number_of(a) else {
                    return Some(Err([name, &words("() needs how far round the path, 0 to 1")[..]].concat()));
                };
                share = v;
            }
            let v = match self.outline(object, self.frame_at(args, 1)) {
                Ok(v) => v,
                Err(why) => return Some(Err(why)),
            };
            let Some((point, way)) = services::walk(&v, share) else { return Some(Err(say("the path has no points"))) };
            return Some(Ok(if same(name, "pointOnPath") {
                Value::array(&[point.0, point.1])
            } else if same(name, "tangentOnPath") {
                Value::array(&[way.0, way.1])
            } else {
                // Turned a quarter clockwise as the frame shows it.
                Value::array(&[-way.1, way.0])
            }));
        }
        None
    }

    // ---- data files --------------------------------------------------------

    fn footage_item(&self, args: &[Value]) -> Result<Value, Vec<u16>> {
        let wanted = self.arg_text(args, 0).ok_or_else(|| say("footage() needs the name of an item in the Project panel"))?;
        let (mut path, mut name, mut rank) = (Vec::new(), Vec::new(), 4);
        for item in &self.scene().assets {
            let Some(asset) = item.as_object() else { continue };
            if asset.text("type") == "folder" {
                continue;
            }
            let item_name = asset.text("name").utf16();
            let file = asset.text("path").utf16();
            let base_at = file.iter().rposition(|&u| u == u16::from(b'/') || u == u16::from(b'\\')).map_or(0, |i| i + 1);
            let base = &file[base_at..];
            let stem = &base[..base.iter().rposition(|&u| u == u16::from(b'.')).unwrap_or(base.len())];
            let fit = if item_name == wanted {
                0
            } else if qtext::equal_ignoring_case(&item_name, &wanted) {
                1
            } else if qtext::equal_ignoring_case(base, &wanted) {
                2
            } else if qtext::equal_ignoring_case(stem, &wanted) {
                3
            } else {
                4
            };
            if fit < rank {
                rank = fit;
                path = file.clone();
                name = item_name;
                if rank == 0 {
                    break;
                }
            }
        }
        if rank == 4 {
            return Err(quoted("there is no item named \"", &wanted, "\" in the Project panel"));
        }
        let mut r = Value::of(eval::FOOTAGE, -1);
        let joined = [&path[..], &[0x1e], &name[..]].concat();
        r.text = Str::Owned(Rc::from(&joined[..]));
        Ok(r)
    }

    fn footage_parts(&self, object: &Value) -> (String, Vec<u16>) {
        let text = object.text(self.program);
        let at = text.iter().position(|&u| u == 0x1e).unwrap_or(text.len());
        (String::from_utf16_lossy(&text[..at]), text.get(at + 1..).unwrap_or(&[]).to_vec())
    }

    fn footage_member(&mut self, object: &Value, name: &[u16]) -> Result<Option<Value>, Vec<u16>> {
        let (path, item) = self.footage_parts(object);
        if same(name, "name") {
            return Ok(Some(Value::text_of(&item)));
        }
        if same(name, "sourceData") || same(name, "sourceText") {
            let file = data::data_file(&path).map_err(|why| say(&why))?;
            if same(name, "sourceText") {
                return Ok(Some(Value::text_of(&words(&file.text))));
            }
            let mut at = Value::of(eval::DATA, -1);
            at.text = Str::Owned(Rc::from(&words(&path)[..]));
            return Ok(Some(data::value_of(&at, &file.root)));
        }
        Ok(None)
    }

    /// Where a Data value is in its file: the file's path, then each step to
    /// it -- "k" and a record's member, "i" and a list's item -- apart by U+001F.
    fn data_node(&self, value: &Value) -> Result<Json, Vec<u16>> {
        let text = String::from_utf16_lossy(value.text(self.program));
        let mut steps = text.split('\u{1f}');
        let file = data::data_file(steps.next().unwrap_or("")).map_err(|why| say(&why))?;
        let mut at = &file.root;
        let nothing = Json::Null;
        for step in steps {
            let key = step.get(1..).unwrap_or("");
            at = if step.starts_with('i') {
                at.as_array().and_then(|a| a.get(key.parse::<usize>().unwrap_or(usize::MAX))).unwrap_or(&nothing)
            } else {
                at.as_object().and_then(|o| o.get(key)).unwrap_or(&nothing)
            };
        }
        Ok(at.clone())
    }

    /// One step further into a data file: a record's member by its name, a
    /// list's item by its number from 0.
    fn data_step(&self, at: &Value, name: Option<&[u16]>, number: f64) -> Result<Value, Vec<u16>> {
        let node = self.data_node(at)?;
        let mut path = at.text(self.program).to_vec();
        let child;
        match &node {
            Json::Array(list) => {
                let i = match name {
                    Some(n) => String::from_utf16_lossy(n).trim().parse::<i32>().map_err(|_| quoted("a list in the data is counted in numbers from 0, not \"", n, "\""))?,
                    None => lround(number),
                };
                if i < 0 || i as usize >= list.len() {
                    return Err(say(&format!("the list has {} items, numbered from 0", list.len())));
                }
                path.push(0x1f);
                path.extend(words(&format!("i{i}")));
                child = list[i as usize].clone();
            }
            Json::Object(record) => {
                let key = match name {
                    Some(n) => String::from_utf16_lossy(n),
                    None => eval::number_text(number),
                };
                let Some(found) = record.get(&key) else { return Err(say(&format!("the data has no \"{key}\" there"))) };
                path.push(0x1f);
                path.extend(words(&format!("k{key}")));
                child = found.clone();
            }
            _ => return Err(say("there is nothing more to ask of that part of the data")),
        }
        let mut next = at.clone();
        next.text = Str::Owned(Rc::from(&path[..]));
        Ok(data::value_of(&next, &child))
    }

    fn data_value(&self, object: &Value, args: &[Value]) -> Result<Value, Vec<u16>> {
        let (path, _) = self.footage_parts(object);
        let file = data::data_file(&path).map_err(|why| say(&why))?;
        if !file.table {
            return Err(say("dataValue([column, row]) reads a .csv or a .tsv; a JSON file is read by sourceData"));
        }
        let Some(which) = args.first().filter(|a| a.kind == eval::ARRAY && a.size >= 2) else {
            return Err(say("dataValue() needs [column, row], each counted from 0"));
        };
        let (column, row) = (lround(which.a[0]), lround(which.a[1]));
        if row < 0 || row as usize >= file.cells.len() {
            return Err(say(&format!("the table has {} rows below its header, numbered from 0", file.cells.len())));
        }
        let cells = &file.cells[row as usize];
        if column < 0 || column as usize >= cells.len() {
            return Err(say(&format!("the table has {} columns, numbered from 0", cells.len())));
        }
        Ok(data::value_of(&Value::default(), &cells[column as usize]))
    }

    // ---- layers ------------------------------------------------------------

    fn parent_index(&self, l: &Layer) -> Option<usize> {
        if l.parent_id.is_empty() {
            return None;
        }
        self.scene().layers.iter().position(|p| p.id == l.parent_id)
    }

    /// The camera the Main is seen through at a frame (activeCameraIndex).
    fn active_camera(&self, frame: f64) -> Option<usize> {
        if self.scene().view_camera_on {
            return None;
        }
        self.scene().layers.iter().position(|l| l.kind == "camera" && l.visible && frame >= l.begins() && frame < l.begins() + l.duration)
    }

    /// What a layer's reference is asked for beyond its properties.
    pub(super) fn layer_member(&mut self, object: &Value, li: usize, name: &[u16]) -> Result<Option<Value>, Vec<u16>> {
        let l = self.f.layer(li);
        if same(name, "transform") {
            let mut v = object.clone();
            v.kind = eval::TRANSFORM_REF;
            return Ok(Some(v));
        }
        if same(name, "index") {
            let i = if object.layer == -2 { self.owner.map_or(-1, |o| o as i32) } else { object.layer };
            return Ok(Some(Value::number(f64::from(i + 1))));
        }
        if same(name, "inPoint") || same(name, "startTime") {
            return Ok(Some(Value::number(l.begins() / self.fps)));
        }
        if same(name, "outPoint") {
            return Ok(Some(Value::number((l.begins() + l.duration) / self.fps)));
        }
        if same(name, "name") {
            return Ok(Some(text_value(&l.name.utf16())));
        }
        // Its text as shown, as After Effects reaches it: text.sourceText.
        // Inside the layer's own Source Text, the text as typed.
        if same(name, "text") {
            let own = self.owner.is_some_and(|o| self.f.layer(o).id == l.id);
            let t = self.comp_frame - l.begins();
            let shown = if own { l.text.clone() } else { self.f.shown_text(li, t) };
            return Ok(Some(text_value(&shown.utf16())));
        }
        if same(name, "marker") {
            let mut v = object.clone();
            v.kind = eval::MARKERS;
            return Ok(Some(v));
        }
        if same(name, "hasParent") {
            return Ok(Some(Value::number(if self.parent_index(l).is_some() { 1.0 } else { 0.0 })));
        }
        if same(name, "parent") {
            return match self.parent_index(l) {
                Some(up) => Ok(Some(Value::of(eval::LAYER_REF, up as i32))),
                None => Err(quoted("\"", &l.name.utf16(), "\" has no parent")),
            };
        }
        // Switched on (its eye), and shown now: on, within its time, and not
        // left out by another layer being isolated.
        if same(name, "enabled") {
            return Ok(Some(Value::number(if l.visible { 1.0 } else { 0.0 })));
        }
        if same(name, "active") {
            let mut now = l.visible && self.comp_frame >= l.begins() && self.comp_frame < l.begins() + l.duration;
            if now && !l.isolated && self.scene().layers.iter().any(|o| o.isolated) {
                now = false;
            }
            return Ok(Some(Value::number(if now { 1.0 } else { 0.0 })));
        }
        Err(quoted("a layer has no \"", name, "\""))
    }

    pub(super) fn project_member(&mut self, object: &Value, name: &[u16]) -> Result<Option<Value>, Vec<u16>> {
        match object.kind {
            eval::COMP => {
                let sc = self.f.scene;
                let shutter = |i: usize, fallback: f64, low: f64, high: f64| {
                    sc.extra.get("shutter").and_then(|v| v.as_array()).map_or(fallback, |a| a.get(i).map_or(fallback, |v| v.to_double(fallback)).clamp(low, high))
                };
                let n = if same(name, "width") {
                    f64::from(sc.width)
                } else if same(name, "height") {
                    f64::from(sc.height)
                } else if same(name, "duration") {
                    f64::from(sc.frames) / self.fps
                } else if same(name, "frameDuration") {
                    1.0 / self.fps
                } else if same(name, "shutterAngle") {
                    shutter(0, 180.0, 0.0, 720.0)
                } else if same(name, "shutterPhase") {
                    shutter(1, -90.0, -360.0, 360.0)
                } else if same(name, "numLayers") {
                    sc.layers.len() as f64
                } else if same(name, "activeCamera") {
                    return match self.active_camera(self.comp_frame) {
                        Some(i) => Ok(Some(Value::of(eval::LAYER_REF, i as i32))),
                        None => Err(say("the Main has no camera at this moment")),
                    };
                } else if same(name, "marker") {
                    return Ok(Some(Value::of(eval::MARKERS, -3)));
                } else {
                    return Ok(None);
                };
                Ok(Some(Value::number(n)))
            }
            eval::MARKERS => {
                let (markers, _) = self.markers(object)?;
                Ok(same(name, "numKeys").then(|| Value::number(markers.len() as f64)))
            }
            eval::MASK_REF => self.mask_member(object, name),
            eval::FOOTAGE => self.footage_member(object, name),
            // A list or a record of a data file: a member by its name, and how
            // many a list -- or a record -- holds.
            eval::DATA => {
                let node = self.data_node(object)?;
                let holds = node.as_object().is_some_and(|o| o.get(&String::from_utf16_lossy(name)).is_some());
                if same(name, "length") && !holds {
                    let n = match &node {
                        Json::Array(a) => a.len(),
                        Json::Object(o) => o.len(),
                        _ => 0,
                    };
                    return Ok(Some(Value::number(n as f64)));
                }
                self.data_step(object, Some(name), 0.0).map(Some)
            }
            eval::PATH_LIST => {
                if same(name, "length") {
                    let v = self.outline(object, object.n)?;
                    return Ok(Some(Value::number(v.points.len() as f64)));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    pub(super) fn project_index(&mut self, object: &Value, which: &Value) -> Option<Result<Value, Vec<u16>>> {
        match object.kind {
            eval::DATA => Some(match which.kind {
                eval::TEXT => {
                    let name = which.text(self.program).to_vec();
                    self.data_step(object, Some(&name), 0.0)
                }
                _ => self.data_step(object, None, number_of(which).unwrap_or(0.0)),
            }),
            eval::PATH_LIST => {
                let v = match self.outline(object, object.n) {
                    Ok(v) => v,
                    Err(why) => return Some(Err(why)),
                };
                let list = match object.size {
                    0 => &v.points,
                    1 => &v.ins,
                    _ => &v.outs,
                };
                let i = lround(number_of(which).unwrap_or(0.0));
                Some(match usize::try_from(i).ok().and_then(|i| list.get(i)) {
                    Some(p) => Ok(Value::array(&[p.0, p.1])),
                    None => Err(say(&format!("the path has {} points, numbered from 0", list.len()))),
                })
            }
            _ => None,
        }
    }

    pub(super) fn project_data_text(&self, value: &Value) -> Option<Vec<u16>> {
        self.data_node(value).ok().map(|node| words(&data::json_text(&node, true)))
    }

    pub(super) fn project_function(&mut self, g: i32, args: &[Value]) -> Option<Result<Value, Vec<u16>>> {
        match g {
            eval::g::MASK => Some(self.mask_of(-2, args)),
            eval::g::FOOTAGE => Some(self.footage_item(args)),
            eval::g::KEY | eval::g::NEAREST_KEY => {
                let own = Value::of(eval::SELF_PROP, -1);
                Some(self.property_key(&own, args, g == eval::g::NEAREST_KEY))
            }
            _ => None,
        }
    }

    pub(super) fn project_method(&mut self, object: &Value, name: &[u16], args: &[Value]) -> Option<Result<Value, Vec<u16>>> {
        if object.kind == eval::FOOTAGE && same(name, "dataValue") {
            return Some(self.data_value(object, args));
        }
        if object.kind == eval::MARKERS && (same(name, "key") || same(name, "nearestKey")) {
            return Some(self.marker_method(object, same(name, "nearestKey"), args));
        }
        let property = object.kind == eval::PROP_REF || object.kind == eval::SELF_PROP;
        if property && (same(name, "key") || same(name, "nearestKey")) {
            return Some(self.property_key(object, args, same(name, "nearestKey")));
        }
        if object.kind == eval::PATH_REF {
            return self.path_method(object, name, args);
        }
        if object.kind != eval::LAYER_REF {
            return None;
        }
        if same(name, "mask") {
            return Some(self.mask_of(object.layer, args));
        }
        // After Effects' Master Properties: what an instance (or a template)
        // shows for its template's control of that name.
        if same(name, "essentialProperty") {
            return Some(self.essential_property(object.layer, args));
        }
        // What a layer's content covers in its own coordinates at a time.
        if same(name, "sourceRectAtTime") {
            return Some(self.index_of(object.layer).map(|li| {
                let t = self.frame_at(args, 0) - self.f.layer(li).begins();
                let extents = args.get(1).is_some_and(|v| truthy(v, self.program));
                let mut r = Value::of(eval::RECT, -1);
                r.size = 4;
                if let Some(s) = services::services() {
                    r.a = s.source_rect(self.f, li, t, extents);
                }
                r
            }));
        }
        // The colour of a layer's own picture round a point in its own coordinates.
        if same(name, "sampleImage") {
            let li = match self.index_of(object.layer) {
                Ok(li) => li,
                Err(why) => return Some(Err(why)),
            };
            let Some(point) = args.first().filter(|a| a.kind == eval::ARRAY && a.size >= 2) else {
                return Some(Err(say("sampleImage() needs a point, [x, y]")));
            };
            let mut radius = (0.5, 0.5);
            if let Some(r) = args.get(1) {
                if r.kind != eval::ARRAY || r.size < 2 {
                    return Some(Err(say("sampleImage()'s radius is [x, y]")));
                }
                radius = (r.a[0].abs(), r.a[1].abs());
            }
            let sample = Sample {
                at: (point.a[0], point.a[1]),
                radius,
                effects: args.get(2).map_or(true, |v| truthy(v, self.program)),
                frame: self.frame_at(args, 3),
            };
            let mut r = Value { kind: eval::ARRAY, size: 4, ..Value::default() };
            if let Some(s) = services::services() {
                r.a = s.sample(self.f, li, sample);
            }
            return Some(Ok(r));
        }
        // A point between a layer's own coordinates and the Main's.
        let turns = ["toComp", "fromComp", "toWorld", "fromWorld", "toCompVec", "fromCompVec", "toWorldVec", "fromWorldVec"];
        if turns.iter().any(|w| same(name, w)) {
            let li = match self.index_of(object.layer) {
                Ok(li) => li,
                Err(why) => return Some(Err(why)),
            };
            let Some(point) = args.first().filter(|a| a.kind == eval::ARRAY && a.size >= 2) else {
                return Some(Err([name, &words("() needs a point, [x, y]")[..]].concat()));
            };
            let mut m = self.f.world_transform(li, self.frame_at(args, 1));
            if name.starts_with(&words("from")[..]) {
                m = match m.inverted() {
                    Some(m) => m,
                    None => return Some(Err(say("that layer is squashed flat: nothing maps back into it"))),
                };
            }
            let mut r = point.clone();
            let (mut x, mut y) = m.map(r.a[0], r.a[1]);
            if name.ends_with(&words("Vec")[..]) {
                let (ox, oy) = m.map(0.0, 0.0);
                x -= ox;
                y -= oy;
            }
            r.a[0] = x;
            r.a[1] = y;
            return Some(Ok(r));
        }
        None
    }
}
