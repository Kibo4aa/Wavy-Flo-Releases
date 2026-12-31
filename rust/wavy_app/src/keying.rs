//! What the keyframe icon in front of a parameter does, alike in every panel: a
//! click puts a key at the playhead or takes the keys off, Alt+click puts an
//! expression on or takes it off, and its menu has both by name. The icon
//! itself is `params::rows::key_icon`.

use std::sync::Arc;

use wavy_core::edit;
use wavy_core::project::{Layer, Property, Wtf8, PROPERTY_COUNT};

use crate::app::State;
use crate::params::rows::{Expression, Key, Press};

/// What the expressions of the curves of one value come to.
pub(crate) fn expression_of(curves: &[&Property]) -> Expression {
    if curves.iter().any(|p| p.has_expression()) {
        Expression::On
    } else if curves.iter().any(|p| !p.expression.is_empty()) {
        Expression::Off
    } else {
        Expression::None
    }
}

fn icon<'a>(curves: &[&Property], tip: &'a str) -> Key<'a> {
    Key { on: curves.iter().any(|p| !p.keys.is_empty()), expression: expression_of(curves), tip }
}

/// The icon of a value kept in extra curves by these names, there only while
/// it is keyed or an expression drives it.
pub(crate) fn of_curves<'a>(l: &Layer, names: &[Wtf8], tip: &'a str) -> Key<'a> {
    let curves: Vec<&Property> = names.iter().filter_map(|id| l.at(l.find_extra(id)?)).collect();
    icon(&curves, tip)
}

/// The icon of a value whose properties `at` are always there.
pub(crate) fn of_properties<'a>(l: &Layer, at: &[usize], tip: &'a str) -> Key<'a> {
    let curves: Vec<&Property> = at.iter().filter_map(|&p| l.at(p)).collect();
    icon(&curves, tip)
}

/// A value set at the layer's frame `t`: a key where it is keyed (or Key Every
/// Change keys it), else its plain value, what an expression reads.
pub(crate) fn write(p: &mut Property, t: f64, v: f64) {
    if p.keys.is_empty() && !edit::key_every_change() {
        p.base = v;
    } else {
        p.keys.edit(|list| wavy_core::keys::set(list, t, v));
    }
}

/// The icon of a value kept in the extra curves `curves`, each with what it
/// shows now, asked for `press`. With neither keys nor an expression left the
/// curves go, and `keep` puts the plain values where the layer has them
/// otherwise. `name`: what the expression is of. One undo step, or the
/// expression dialog.
pub(crate) fn press(s: &mut State, li: usize, press: Press, name: &str, curves: &[(Wtf8, f64)], keep: impl Fn(&mut Layer, &[f64])) {
    let Some(l) = s.scene.layers.get(li) else { return };
    let t = s.scene.frame - l.start;
    let at: Vec<Option<&Property>> = curves.iter().map(|(id, _)| l.at(l.find_extra(id)?)).collect();
    // The curves' own values, never what an expression makes of them.
    let own: Vec<f64> = at.iter().zip(curves).map(|(p, (_, shown))| p.map_or(*shown, |p| p.keyed_at(t))).collect();
    let keyed = at.iter().flatten().any(|p| !p.keys.is_empty());
    let written = at.iter().flatten().any(|p| !p.expression.is_empty());
    let gone = match press {
        Press::None => return,
        Press::WriteExpression => return crate::expressions::open_curves(s, li, name, curves.iter().map(|c| c.0.clone()).zip(own).collect()),
        Press::Expression if !written => return crate::expressions::open_curves(s, li, name, curves.iter().map(|c| c.0.clone()).zip(own).collect()),
        Press::Expression => !keyed,
        Press::Keys if keyed => !written,
        Press::Keys | Press::KeyHere => {
            s.change(|scene| {
                let l = Arc::make_mut(&mut scene.layers[li]);
                for ((id, _), &v) in curves.iter().zip(&own) {
                    let made = l.add_extra(id, v);
                    if let Some(p) = l.at_mut(made) {
                        p.keys.edit(|list| wavy_core::keys::set(list, t, v));
                    }
                }
            });
            return;
        }
    };
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        for ((id, _), &v) in curves.iter().zip(&own) {
            if gone {
                l.remove_extra(id);
            } else if let Some(p) = l.find_extra(id).and_then(|c| l.at_mut(c)) {
                if press == Press::Keys {
                    p.keys.edit(|list| list.clear());
                    p.base = v;
                } else {
                    edit::set_expression_text(p, "");
                }
            }
        }
        if gone {
            keep(l, &own);
        }
    });
    // Picks go by a curve's place, which those after it have just changed.
    s.keys.retain(|&(i, p, _)| i != li || p < PROPERTY_COUNT);
    s.timeline.expression = None;
}

/// [`press`] of a value whose properties `at` are always there.
pub(crate) fn press_properties(s: &mut State, li: usize, press: Press, at: &[usize]) {
    let Some(l) = s.scene.layers.get(li) else { return };
    let t = s.scene.frame - l.start;
    let key = of_properties(l, at, "");
    let own: Vec<(usize, f64)> = at.iter().filter(|&&p| l.at(p).is_some()).map(|&p| (p, l.keyed_at(p, t))).collect();
    match press {
        Press::None => {}
        Press::Keys => s.change(|scene| {
            for &(p, v) in &own {
                edit::set_animated(scene, li, p, t, v, !key.on);
            }
        }),
        Press::KeyHere => s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[li]);
            for &(p, v) in &own {
                if let Some(p) = l.at_mut(p) {
                    p.keys.edit(|list| wavy_core::keys::set(list, t, v));
                }
            }
        }),
        Press::Expression if key.expression != Expression::None => {
            s.change(|scene| {
                for &p in at {
                    edit::set_expression(scene, li, p, "");
                }
            });
            s.timeline.expression = None;
        }
        Press::Expression | Press::WriteExpression => crate::expressions::open(s, li, at.to_vec()),
    }
    if press == Press::Keys && key.on {
        s.keys.retain(|&(i, p, _)| i != li || !at.contains(&p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{settings, Json};

    fn with_glow() -> State {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "text", &Wtf8::new());
        s.chosen = Some(0);
        s.scene.frame = 10.0;
        s
    }

    fn asked(s: &mut State, what: Press) {
        press(s, 0, what, "Radius", &[("Glow/radius".into(), 12.0)], |l, v| settings::keep(l, "Glow", "radius", Json::Double(v[0])));
    }

    fn curve(s: &State) -> Option<&Property> {
        let l = &s.scene.layers[0];
        l.at(l.find_extra(&"Glow/radius".into())?)
    }

    fn driven(s: &mut State, text: &str) {
        let l = Arc::make_mut(&mut s.scene.layers[0]);
        let c = l.add_extra(&"Glow/radius".into(), 12.0);
        edit::set_expression_text(l.at_mut(c).unwrap(), text);
    }

    /// A click keys the value where the playhead is; another takes every key
    /// off and leaves the value.
    #[test]
    fn a_click_keys_and_another_takes_the_keys_off() {
        let mut s = with_glow();
        asked(&mut s, Press::Keys);
        assert_eq!(curve(&s).map(|p| (p.keys.len(), p.keyed_at(10.0))), Some((1, 12.0)));
        s.scene.frame = 20.0;
        asked(&mut s, Press::KeyHere);
        assert_eq!(curve(&s).map(|p| p.keys.len()), Some(2), "a second key, the first kept");
        asked(&mut s, Press::Keys);
        assert!(curve(&s).is_none());
        assert_eq!(settings::kept(&s.scene.layers[0], "Glow", "radius").map(|v| v.to_double(0.0)), Some(12.0));
    }

    /// Taking the keys off leaves the expression, taking the expression off
    /// leaves the keys, and neither bakes in what the expression gave.
    #[test]
    fn keys_and_the_expression_come_off_apart() {
        let mut s = with_glow();
        asked(&mut s, Press::Keys);
        driven(&mut s, "value + 100");
        asked(&mut s, Press::Keys);
        let p = curve(&s).expect("kept for its expression");
        assert!(p.keys.is_empty() && p.has_expression() && p.base == 12.0);
        asked(&mut s, Press::Keys);
        asked(&mut s, Press::Expression);
        let p = curve(&s).expect("kept for its keys");
        assert!(p.keys.len() == 1 && p.expression.is_empty() && p.keyed_at(10.0) == 12.0);
        // With no keys either, the curve goes and the plain value stays.
        asked(&mut s, Press::Keys);
        driven(&mut s, "value + 100");
        asked(&mut s, Press::Expression);
        assert!(curve(&s).is_none());
        assert_eq!(settings::kept(&s.scene.layers[0], "Glow", "radius").map(|v| v.to_double(0.0)), Some(12.0));
    }

    /// Asked for on a value with no curve yet, the expression is written
    /// first: nothing changes until it is applied.
    #[test]
    fn an_expression_is_asked_for_before_anything_changes() {
        let mut s = with_glow();
        asked(&mut s, Press::Expression);
        assert!(s.expression_edit.is_some() && curve(&s).is_none());
        crate::expressions::apply_for_tests(&mut s, "value * 2");
        let p = curve(&s).expect("made with the expression");
        assert!(p.keys.is_empty() && p.has_expression() && p.base == 12.0);
        let l = &s.scene.layers[0];
        assert_eq!(of_curves(l, &["Glow/radius".into()], "").expression, Expression::On);
    }
}
