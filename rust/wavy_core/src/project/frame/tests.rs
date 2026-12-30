//! What expressions read of a project, after expressions_checks.cpp.

use super::*;
use crate::project::read_project;
use crate::project::slot;

/// A Main of 30 frames a second holding these layers (and more of the project).
fn scene(layers: &str, more: &str) -> Scene {
    let text = format!(
        r##"{{"format": "wavy-flo", "composition": {{"width": 640, "height": 360, "fps": 30, "duration": 120}},
            "layers": [{layers}]{more}}}"##
    );
    read_project(text.as_bytes()).expect("the project reads")
}

fn shape(name: &str, more: &str) -> String {
    format!(r##"{{"id": "{name}", "name": "{name}", "type": "shape", "shapeKind": "rect", "duration": 120{more}}}"##)
}

/// Rotation of layer 0 as `expression` makes it at frame `t`, and why it failed.
fn ask(s: &Scene, expression: &str, t: f64) -> (f64, Option<String>) {
    let mut s = s.clone();
    let l = std::sync::Arc::make_mut(&mut s.layers[0]);
    crate::edit::set_expression_text(&mut l.p[slot::ROTATION], expression);
    let f = Frames::new(&s);
    (f.value(0, slot::ROTATION as i32, t), f.expression_failure(0, slot::ROTATION, t))
}

fn gives(s: &Scene, expression: &str, t: f64, wanted: f64) {
    let (got, why) = ask(s, expression, t);
    assert!(why.is_none() && (got - wanted).abs() < 1e-6, "{expression} at {t}: {got}, not {wanted} ({why:?})");
}

fn fails(s: &Scene, expression: &str, with: &str) {
    let (_, why) = ask(s, expression, 0.0);
    assert!(why.as_deref().is_some_and(|w| w.contains(with)), "{expression}: {why:?} does not say {with}");
}

#[test]
fn source_text_is_worked_out_frame_by_frame() {
    let text = |expression: &str| {
        let quoted = expression.replace('\\', "\\\\").replace('"', "\\\"");
        scene(&format!(r##"{{"id": "t", "name": "Title", "type": "text", "text": "Hi", "duration": 120, "textExpression": "{quoted}"}}"##), "")
    };
    let shown = |expression: &str, t: f64| Frames::new(&text(expression)).shown_text_and_why(0, t);
    let says = |expression: &str, t: f64, wanted: &str| {
        let (got, why) = shown(expression, t);
        assert!(why.is_none() && got.to_str() == wanted, "{expression} at {t}: {:?}, not {wanted} ({why:?})", got.to_str());
    };
    says("Math.floor(time) + \" s\"", 45.0, "1 s");
    says("value + \"!\"", 0.0, "Hi!");
    says("value.toUpperCase()", 0.0, "HI");
    says("thisLayer.name", 0.0, "Title");
    says("(1234567.5).toLocaleString()", 0.0, "1,234,567.5");
    says("(1234567).toLocaleString(\"id-ID\")", 0.0, "1.234.567");
    says("(3).toFixed(2)", 0.0, "3.00");
    says("String(7).padStart(2, \"0\")", 0.0, "07");
    says("value.slice(0, Math.floor(time * 30))", 1.0, "H");
    // Text that reads itself ends in the text as typed, and says why.
    let (got, _) = shown("thisLayer.text.sourceText + \"a\"", 0.0);
    assert!(got.to_str().starts_with("Hi"), "{:?}", got.to_str());
    let (got, why) = shown("wiggle(2, 10)", 0.0);
    assert_eq!(got.to_str(), "Hi");
    assert!(why.is_some(), "wiggle() on Source Text says it moves numbers");
    // Off: the text as typed; drawn, the scene holds the answer.
    let mut s = text("\"On\"");
    let drawn = with_shown(&s, 0.0).expect("a Source Text");
    assert_eq!(drawn.layers[0].text.to_str(), "On");
    assert!(!has_text_expressions(&drawn));
    std::sync::Arc::make_mut(&mut s.layers[0]).extra.insert("textExpressionOn", crate::project::Json::Bool(false));
    assert!(with_shown(&s, 0.0).is_none());
}

#[test]
fn markers_keys_and_layers_are_read() {
    let s = scene(
        &[
            shape("Spin", r##", "startFrame": 10, "properties": {"rotation": {"value": 0, "keyframes": [{"time": 0, "value": 0}, {"time": 30, "value": 300}, {"time": 60, "value": 100}]}, "positionX": {"value": 100, "keyframes": [{"time": 0, "value": 100}, {"time": 30, "value": 200}]}, "positionY": {"value": 0, "keyframes": [{"time": 15, "value": 40}]}}, "markers": [{"frame": 5, "label": "own", "duration": 30}]"##),
            shape("Turned", r##", "parentId": "Spin""##),
            shape("Free", r##", "properties": {"positionX": {"value": 320}, "positionY": {"value": 180}, "rotation": {"value": 30}, "scaleX": {"value": 2}, "scaleY": {"value": 0.5}}"##),
        ]
        .join(","),
        r##", "markers": [{"frame": 15, "label": "one"}, {"frame": 45, "label": "two", "beat": true}]"##,
    );
    gives(&s, "numKeys", 0.0, 3.0);
    gives(&s, "thisProperty.numKeys", 0.0, 3.0);
    gives(&s, "key(2).time", 0.0, 40.0 / 30.0);
    gives(&s, "key(2).value", 0.0, 300.0);
    gives(&s, "key(3).index", 0.0, 3.0);
    gives(&s, "nearestKey(1.5).index", 0.0, 2.0);
    gives(&s, "nearestKey(1.9).index", 0.0, 3.0);
    fails(&s, "key(4).value", "no key 4");
    fails(&s, "thisComp.layer('Free').transform.scale.key(1).time", "no keyframes");
    // A position's keys are where X or Y is keyed.
    gives(&s, "transform.position.numKeys", 0.0, 3.0);
    gives(&s, "transform.position.key(2).value[1]", 0.0, 40.0);
    gives(&s, "transform.position.key(2)[0]", 0.0, 150.0);
    gives(&s, "var key = 2; key = key * 3; key", 0.0, 6.0);
    // Markers: the Main's, and a layer's own counted from where its source begins.
    gives(&s, "thisComp.marker.numKeys", 0.0, 2.0);
    gives(&s, "thisComp.marker.key(2).time", 0.0, 1.5);
    gives(&s, "thisComp.marker.key(\"two\").index", 0.0, 2.0);
    gives(&s, "thisComp.marker.nearestKey(0.6).time", 0.0, 0.5);
    gives(&s, "thisLayer.marker.key(1).time", 0.0, 15.0 / 30.0);
    gives(&s, "thisLayer.marker.key(\"own\").duration", 0.0, 1.0);
    fails(&s, "thisComp.marker.key(3)", "no marker 3");
    // Parents, switches, the Main.
    gives(&s, "thisComp.layer('Turned').hasParent ? thisComp.layer('Turned').parent.index : 0", 0.0, 1.0);
    fails(&s, "thisLayer.parent.index", "has no parent");
    gives(&s, "thisLayer.enabled + thisLayer.active * 10", 0.0, 11.0);
    gives(&s, "thisComp.shutterAngle + thisComp.shutterPhase", 0.0, 90.0);
    fails(&s, "thisComp.activeCamera.index", "no camera");
    // Points between a layer and the Main.
    let world = Frames::new(&s).world_transform(2, 10.0);
    let to = world.map(10.0, 5.0);
    gives(&s, "thisComp.layer('Free').toComp([10, 5])[0]", 0.0, to.0);
    gives(&s, "thisComp.layer('Free').toWorld([10, 5])[1]", 0.0, to.1);
    gives(&s, "thisComp.layer('Free').fromComp(thisComp.layer('Free').toComp([10, 5]))[1]", 0.0, 5.0);
    gives(&s, "thisComp.layer('Free').fromCompVec(thisComp.layer('Free').toCompVec([7, 3]))[0]", 0.0, 7.0);
}

#[test]
fn data_files_are_read_by_their_names() {
    let folder = std::env::temp_dir().join(format!("wavy-data-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let table = folder.join("score.csv");
    let record = folder.join("shop.json");
    std::fs::write(&table, "Team,Score\nAnjim,7\nKibo,12\n").expect("written");
    std::fs::write(&record, r#"{"name": "Toko", "prices": [5, 9, 11, 13, 20], "open": true, "size": {"w": 4}}"#).expect("written");
    crate::project::data::forget();
    let path = |p: &std::path::Path| p.to_string_lossy().replace('\\', "\\\\");
    let s = scene(
        &shape("Reader", ""),
        &format!(
            r##", "assets": [{{"name": "score.csv", "path": "{}", "type": "data"}}, {{"name": "shop.json", "path": "{}", "type": "data"}}]"##,
            path(&table),
            path(&record)
        ),
    );
    gives(&s, "footage(\"score.csv\").dataValue([1, 1])", 0.0, 12.0);
    gives(&s, "footage(\"score\").sourceData.length", 0.0, 2.0);
    gives(&s, "footage(\"SCORE.CSV\").sourceData[0].Score", 0.0, 7.0);
    gives(&s, "footage(\"shop.json\").sourceData.prices[4] + footage(\"shop.json\").sourceData.size.w", 0.0, 24.0);
    gives(&s, "footage(\"shop.json\").sourceData[\"prices\"].length", 0.0, 5.0);
    gives(&s, "var d = footage(\"shop.json\").sourceData; d.open + d.name.length", 0.0, 5.0);
    fails(&s, "footage(\"gone\")", "no item named");
    fails(&s, "footage(\"shop.json\").dataValue([0, 0])", "sourceData");
    fails(&s, "footage(\"score.csv\").dataValue([0, 5])", "rows");
    let _ = std::fs::remove_file(&table);
    let _ = std::fs::remove_file(&record);
    let _ = std::fs::remove_dir(&folder);
}

/// Past what the C++ read: loops, ++ and --, functions that return and call
/// themselves, switch, and smooth(); a loop that never ends stopped with a
/// word, not a frame that never comes.
#[test]
fn loops_functions_and_switch_run_as_javascript_does() {
    let s = scene(&shape("Spin", r##", "properties": {"rotation": {"value": 0, "keyframes": [{"time": 0, "value": 0}, {"time": 30, "value": 300}]}}"##), "");
    gives(&s, "var t = 0; for (var i = 1; i <= 4; i++) t += i; t", 0.0, 10.0);
    gives(&s, "var t = 0; var i = 10; while (i > 0) { i -= 3; t++; } t", 0.0, 4.0);
    gives(&s, "var n = 0; do { n += 5; } while (n < 12); n", 0.0, 15.0);
    gives(&s, "var t = 0; for (var i = 0; i < 10; ++i) { if (i % 2) continue; if (i > 6) break; t += i; } t", 0.0, 12.0);
    gives(&s, "var x = 5; var y = x++; y * 10 + x", 0.0, 56.0);
    gives(&s, "var x = 5; --x; x--; x", 0.0, 3.0);
    // Functions: declared below where they are called, recursive, with their own variables.
    gives(&s, "twice(fact(4)); function fact(n) { if (n <= 1) return 1; return n * fact(n - 1); } function twice(v) { var k = 2; return v * k; }", 0.0, 48.0);
    gives(&s, "var k = 7; function f(a) { var k = a + 1; return k; } f(1) + k", 0.0, 9.0);
    gives(&s, "function sum(a, b, c) { return a + b; } sum(2, 3)", 0.0, 5.0);
    gives(&s, "function pair() { return [3, 4]; } length(pair())", 0.0, 5.0);
    // The bounce people paste: a function of time, its value at the end.
    gives(&s, "function bounce(t) { var amp = 10, freq = 2, decay = 4; return amp * Math.sin(freq * t * 2 * Math.PI) / Math.exp(decay * t); } bounce(0.125)", 0.0, 10.0 * (0.5f64 * std::f64::consts::PI).sin() / (0.5f64).exp());
    // switch: on from the case that matches, until a break; else the default.
    gives(&s, "var r = 0; switch (2) { case 1: r = 10; break; case 2: r = 20; case 3: r += 1; break; default: r = 99; } r", 0.0, 21.0);
    gives(&s, "var r = 0; switch ('b') { case 'a': r = 1; break; default: r = 7; } r", 0.0, 7.0);
    gives(&s, "var r = 0; for (var i = 0; i < 3; i++) { switch (i) { case 1: continue; default: r += 10; } r += 1; } r", 0.0, 22.0);
    // A return outside any function ends the expression there.
    gives(&s, "var a = 3; return a * 2; a = 100;", 0.0, 6.0);
    // smooth(): the keyed rotation averaged about the moment, a line staying a line.
    gives(&s, "smooth(0.2, 5)", 15.0, 150.0);
    gives(&s, "thisProperty.smooth(0.2, 1)", 15.0, 150.0);
    gives(&s, "var smooth = 3; smooth * 2", 0.0, 6.0);
    // Mistakes said as such.
    fails(&s, "while (true) {}", "runs too long");
    fails(&s, "function f(n) { return f(n + 1); } f(1)", "too deeply");
    fails(&s, "break;", "outside every loop");
    fails(&s, "function f(a) { return a; } f", "is a function");
    fails(&s, "function f() { return 1; } function f() { return 2; } f()", "declared twice");
}

/// `var p = thisComp.layer("Spin").transform.position` holds the property,
/// not what it reads as then: its value at other times, its keys and its loops
/// may be asked of it, in a function too, while p[0] and p * 2 still read it.
#[test]
fn a_property_kept_in_a_variable_is_still_that_property() {
    let s = scene(
        &[
            shape("me", ""),
            shape("Spin", r##", "startFrame": 10, "properties": {"rotation": {"value": 0, "keyframes": [{"time": 0, "value": 0}, {"time": 30, "value": 300}]}, "positionX": {"value": 100, "keyframes": [{"time": 0, "value": 100}, {"time": 30, "value": 200}]}, "positionY": {"value": 50}}"##),
        ]
        .join(","),
        "",
    );
    let p = |then: &str| format!("var p = thisComp.layer(\"Spin\").transform.position; {then}");
    let r = |then: &str| format!("r = thisComp.layer(\"Spin\").rotation; {then}");
    gives(&s, &p("p.valueAtTime(25 / 30)[0]"), 0.0, 150.0);
    gives(&s, &p("p[0] + p[1]"), 25.0, 200.0);
    gives(&s, &p("p.velocityAtTime(25 / 30)[0] + p.speedAtTime(25 / 30)"), 0.0, 200.0);
    gives(&s, &p("p.numKeys * 10 + p.key(2).value[0] / 100"), 0.0, 22.0);
    gives(&s, &p("p.length"), 0.0, 2.0);
    gives(&s, &p("p.value[1]"), 0.0, 50.0);
    gives(&s, &p("var q = p; q = q * 2; q[0] + p[0]"), 10.0, 300.0);
    gives(&s, &p("p += [1, 1]; p[0]"), 10.0, 101.0);
    gives(&s, &r("r + 1"), 25.0, 151.0);
    gives(&s, &r("var late = r.valueAtTime(time - 5 / 30); r - late"), 25.0, 50.0);
    // Handed to a function, and given back by one.
    gives(&s, "function late(of, by) { return of.valueAtTime(time - by); } late(thisComp.layer(\"Spin\").rotation, 5 / 30)", 30.0, 150.0);
    gives(&s, "function late(of, by) { return of.valueAtTime(time - by); } var r = thisComp.layer(\"Spin\").rotation; late(r, 0.5) + r", 25.0, 150.0);
    gives(&s, "function pick(n) { return thisComp.layer(n).rotation; } pick(\"Spin\").valueAtTime(1)", 0.0, 200.0);
    gives(&s, "var own = thisProperty; own.valueAtTime(0) + own", 0.0, 0.0);
    // Another property's keys looped and its value wandering.
    gives(&s, &r("r.loopOut(\"cycle\")"), 55.0, 150.0);
    gives(&s, "thisComp.layer(\"Spin\").rotation.loopOut(\"offset\")", 55.0, 450.0);
    gives(&s, &r("r.loopIn()"), 0.0, 200.0);
    gives(&s, &p("p.loopOut(\"pingpong\")[0]"), 55.0, 150.0);
    gives(&s, &r("r.loopOutDuration(\"cycle\", 10 / 30)"), 45.0, 250.0);
    gives(&s, &r("r.wiggle(2, 0)"), 25.0, 150.0);
    gives(&s, &r("Math.abs(r.wiggle(2, 50) - r) <= 50 && r.wiggle(2, 50) != r"), 25.0, 1.0);
    fails(&s, &r("r.loopOut(\"round\")"), "knows cycle, pingpong, offset and continue");
    // posterizeTime moves what a variable reads, in a function too.
    gives(&s, &r("var now = r + 0; posterizeTime(2); now * 1000 + r"), 32.0, 220_200.0);
    gives(&s, &r("function still() { posterizeTime(2); return 0; } var now = r + 0; still(); now * 1000 + r"), 32.0, 220_200.0);
    // A part of an array set by its number, as JavaScript sets it.
    gives(&s, &p("p[0] = 7; p[1] += 1; p[0] + p[1]"), 0.0, 58.0);
    gives(&s, "var a = [1, 2]; a[2] = 3; a[0] *= 10; a[1] -= 1; a[2] /= 2; a[0] + a[1] + a[2] + a.length", 0.0, 15.5);
    gives(&s, "var a = [1, 2]; for (var i = 0; i < 2; i++) a[i] = a[i] + i * 10; a[0] * 100 + a[1]", 0.0, 112.0);
    fails(&s, "var a = [1, 2]; a[3] = 1; a[0]", "at most four numbers, one after another");
    fails(&s, "var a = 5; a[0] = 1; a", "only an array's parts");
}

/// A row of `count` layers, the first keyed, each of the others moved by
/// `expression`.
fn row(count: usize, expression: &str) -> Scene {
    let first = shape("L1", r##", "properties": {"positionX": {"value": 5, "keyframes": [{"time": 0, "value": 5}, {"time": 30, "value": 35}]}}"##);
    let mut layers = vec![first];
    layers.extend((2..=count).map(|k| shape(&format!("L{k}"), "")));
    let mut s = scene(&layers.join(","), "");
    for l in s.layers.iter_mut().skip(1) {
        let l = std::sync::Arc::make_mut(l);
        crate::edit::set_expression_text(&mut l.p[slot::POSITION_X], expression);
    }
    s
}

/// Each layer following the one before, as far as the row goes, on a thread of
/// ordinary stack: worked out once each, however often a step asks (three
/// times as often at every step would never end).
#[test]
fn a_long_row_of_followers_reaches_its_first() {
    let last = |s: &Scene, t: f64| Frames::new(s).value(s.layers.len() - 1, slot::POSITION_X as i32, t);
    let s = row(40, "var p = thisComp.layer(index - 1).transform.position; p[0] + p[0] * 0 + p[0] * 0 + 1");
    assert_eq!(last(&s, 15.0), 20.0 + 39.0);
    let s = row(40, "thisComp.layer(index - 1).transform.position[0] + thisComp.layer(index - 1).transform.position[0] * 0 + 1");
    assert_eq!(last(&s, 15.0), 20.0 + 39.0);
    // One frame late behind another, 25 of them: the first as it was 24 frames ago.
    let s = row(25, "var p = thisComp.layer(index - 1).transform.position; p.valueAtTime(time - thisComp.frameDuration)[0]");
    assert!((last(&s, 40.0) - 21.0).abs() < 1e-6, "{}", last(&s, 40.0));
    let s = row(1900, "function on(x) { if (x > -1e9) { return [x + 1, 0]; } return [0, 0]; } var p = thisComp.layer(index - 1).transform.position; on(p[0])[0]");
    assert_eq!(last(&s, 15.0), 20.0 + 1899.0);
}

/// Within its own expression a property is what its keys make it, asked for
/// by any name and by any way round.
#[test]
fn an_expression_that_reads_itself_reads_the_keys() {
    let s = scene(&[shape("me", r##", "properties": {"rotation": {"value": 0, "keyframes": [{"time": 0, "value": 0}, {"time": 30, "value": 300}]}}"##), shape("you", "")].join(","), "");
    gives(&s, "thisLayer.rotation + 1", 15.0, 151.0);
    gives(&s, "thisComp.layer(\"me\").transform.rotation.valueAtTime(0.1) + 1", 15.0, 31.0);
    let mut both = s.clone();
    crate::edit::set_expression_text(&mut std::sync::Arc::make_mut(&mut both.layers[1]).p[slot::ROTATION], "thisComp.layer(\"me\").rotation * 2");
    gives(&both, "thisComp.layer(\"you\").rotation + 1", 15.0, 301.0);
    // Whichever is asked for first, and again.
    crate::edit::set_expression_text(&mut std::sync::Arc::make_mut(&mut both.layers[0]).p[slot::ROTATION], "thisComp.layer(\"you\").rotation + 1");
    let f = Frames::new(&both);
    let turn = |li: usize| f.value(li, slot::ROTATION as i32, 15.0);
    assert_eq!([turn(0), turn(1), turn(0), turn(1)], [301.0, 2.0, 301.0, 2.0]);
    // Twenty that all read one another end, and the same whenever asked.
    let mut all = row(20, "var s = 1; for (var i = 1; i <= 20; i++) { s += thisComp.layer(i).position[0] / 1000; } s");
    crate::edit::set_expression_text(&mut std::sync::Arc::make_mut(&mut all.layers[0]).p[slot::POSITION_X], "thisComp.layer(20).position[0] / 2");
    let at = |li: usize| Frames::new(&all).value(li, slot::POSITION_X as i32, 3.0);
    let again = Frames::new(&all);
    let whole: Vec<f64> = (0..20).map(|li| again.value(li, slot::POSITION_X as i32, 3.0)).collect();
    assert!(whole.iter().all(|v| v.is_finite()));
    assert_eq!([at(19), at(0), at(7)], [whole[19], whole[0], whole[7]]);
}

/// After Effects' loopOutDuration and loopInDuration -- a length of time
/// looped, or all from where the layer begins (to where it ends) -- and
/// hexToRgb.
#[test]
fn loops_over_a_length_of_time_and_colours_from_hex() {
    // Keys at 10, 30 and 60 of a layer 120 frames long, begun at frame 0.
    let s = scene(&shape("Spin", r##", "properties": {"rotation": {"value": 0, "keyframes": [{"time": 10, "value": 0}, {"time": 30, "value": 300}, {"time": 60, "value": 100}]}}"##), "");
    let at = |t: f64| ask(&s, "value", t).0;
    // The last second looped: 75 is 45 again, 95 is 35; before the last key, the keys.
    gives(&s, "loopOutDuration('cycle', 1)", 75.0, at(45.0));
    gives(&s, "thisProperty.loopOutDuration('cycle', 1)", 95.0, at(35.0));
    gives(&s, "loopOutDuration('cycle', 1)", 50.0, at(50.0));
    // None: from where the layer begins, not from the first key (loopOut's).
    gives(&s, "loopOutDuration('cycle')", 70.0, at(10.0));
    gives(&s, "loopOutDuration()", 100.0, at(40.0));
    gives(&s, "loopOut('cycle')", 70.0, at(20.0));
    // Offset carries each loop's change on; pingpong comes back.
    gives(&s, "loopOutDuration('offset', 1)", 75.0, at(45.0) - 200.0);
    gives(&s, "loopOutDuration('pingpong', 1)", 70.0, at(50.0));
    // loopInDuration: the first second before the first key; none, to the layer's end.
    gives(&s, "loopInDuration('cycle', 1)", 5.0, at(35.0));
    gives(&s, "thisProperty.loopInDuration('cycle', 1)", 0.0, at(30.0));
    gives(&s, "loopInDuration()", 5.0, at(115.0));
    fails(&s, "loopOutDuration('around', 1)", "knows cycle");
    // hexToRgb: [red, green, blue, alpha], each 0..1.
    gives(&s, "hexToRgb('#FF8000')[1]", 0.0, 128.0 / 255.0);
    gives(&s, "hexToRgb('FF000080')[3]", 0.0, 128.0 / 255.0);
    gives(&s, "hexToRgb('0x00ff00')[1] + hexToRgb('#00FF00')[3]", 0.0, 2.0);
    gives(&s, "hexToRgb('#abc')[2]", 0.0, 204.0 / 255.0);
    gives(&s, "var c = hexToRgb('#336699'); c[0] * 255", 0.0, 51.0);
    fails(&s, "hexToRgb('#12345')", "hexToRgb cannot read");
    fails(&s, "hexToRgb(5)", "hexToRgb needs");
    fails(&s, "Math.hexToRgb('#fff')", "Math has no");
}

/// essentialProperty(): an instance's Master Property as it shows it -- its
/// own value, else its template's -- read by name from another layer.
#[test]
fn an_instances_essential_properties_are_read_by_name() {
    let template = r##"{"id": "t", "name": "Box", "type": "group", "duration": 120,
        "essentialGraphics": {"controls": [
            {"id": "c1", "kind": "property", "layer": "a", "properties": ["p:5"], "label": "Fade"},
            {"id": "c2", "kind": "text", "layer": "a", "label": "Title"},
            {"id": "c3", "kind": "property", "layer": "a", "properties": ["p:0", "p:1"]}]}}"##;
    let inside = r##"{"id": "a", "name": "Words", "type": "text", "text": "Master", "groupId": "t", "duration": 120,
        "properties": {"opacity": {"value": 0.5}, "positionX": {"value": 10}, "positionY": {"value": 20}}}"##;
    let instance = r##"{"id": "i", "name": "Box 2", "type": "group", "duration": 120, "instanceOf": "t",
        "essentialOwn": ["c2"], "essentialValues": {"c2": "Mine"}}"##;
    let layers = [shape("reader", ""), instance.to_string(), template.to_string(), inside.to_string()].join(",");
    let s = scene(&layers, "");
    gives(&s, r#"thisComp.layer("Box 2").essentialProperty("Fade") * 100"#, 0.0, 50.0);
    gives(&s, r#"thisComp.layer("Box 2").essentialProperty("Title").length"#, 0.0, 4.0);
    gives(&s, r#"thisComp.layer("Box").essentialProperty("Title").length"#, 0.0, 6.0);
    gives(&s, r#"thisComp.layer("Box 2").essentialProperty("Words · Position")[1]"#, 0.0, 20.0);
    fails(&s, r#"thisComp.layer("Box 2").essentialProperty("Nothing")"#, "no Essential Property");
    fails(&s, r#"thisComp.layer("reader").essentialProperty("Fade")"#, "only a group");
}

/// An expression on a part of an effect's point or colour sees the whole as
/// `value` and may give the whole back, each part taking its own; a number,
/// and one worked out on every axis alike, stand as they always did.
#[test]
fn an_expression_on_a_point_or_a_colour_is_of_the_whole() {
    use crate::project::{Layer, Wtf8};
    let mut s = scene(&shape("a", ""), "");
    let ids = ["Flare/center.x", "Flare/center.y", "Fill/color.r", "Fill/color.g", "Fill/color.b", "Fill/color.a", "Flare/size"];
    let write = |l: &mut Layer, id: &str, base: f64, text: &str| {
        let at = l.add_extra(&Wtf8::from(id), base);
        l.at_mut(at).expect("made").base = base;
        crate::edit::set_expression_text(l.at_mut(at).expect("made"), text);
    };
    let l = std::sync::Arc::make_mut(&mut s.layers[0]);
    for (k, id) in ids.iter().enumerate() {
        let text = match k {
            0 | 1 => "[value[0] + value[1], value[1] * 2]",
            2..=5 => "[1, value[1], 0.25, value[3] / 2]",
            _ => "value + 1",
        };
        write(l, id, 10.0 * (k as f64 + 1.0), text);
    }
    let frames = Frames::new(&s);
    let now = |id: &str| frames.value(0, s.layers[0].find_extra(&Wtf8::from(id)).expect("there") as i32, 0.0);
    assert_eq!(ids.map(now), [30.0, 40.0, 1.0, 40.0, 0.25, 30.0, 71.0]);
}
