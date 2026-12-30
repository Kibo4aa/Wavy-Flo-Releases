// The moves Quick Animate makes, shared by its panel and its commands.
// `length` is in frames; every move starts at the playhead and keeps where the
// layer already is as where it ends (or starts, for the ways out).
var QuickAnimate = (function () {
  function selected() {
    var layers = wavy.project.selection;
    if (!layers.length) wavy.alert('Select one or more layers first.');
    return layers;
  }
  function here() { return Math.round(wavy.project.frame); }
  function each(fn) {
    var at = here();
    selected().forEach(function (layer) { fn(layer, at); });
  }
  function key(prop, frame, value, ease) {
    prop.setAt(frame, value);
    if (ease) prop.ease(frame, ease);
  }
  return {
    fadeIn: function (length) {
      each(function (l, at) {
        var to = l.opacity.valueAt(at + length) || 1;
        key(l.opacity, at, 0, 'easeOut');
        key(l.opacity, at + length, to, 'easeIn');
      });
    },
    fadeOut: function (length) {
      each(function (l, at) {
        var from = l.opacity.valueAt(at);
        key(l.opacity, at, from, 'easeOut');
        key(l.opacity, at + length, 0, 'easeIn');
      });
    },
    popIn: function (length) {
      each(function (l, at) {
        var s = l.scale.valueAt(at + length);
        var over = Math.max(2, Math.round(length * 0.6));
        key(l.scale, at, [0, 0], 'easeOut');
        key(l.scale, at + over, [s[0] * 1.12, s[1] * 1.12], 'easeInOut');
        key(l.scale, at + length, s, 'easeIn');
      });
    },
    popOut: function (length) {
      each(function (l, at) {
        var s = l.scale.valueAt(at);
        var under = Math.max(1, Math.round(length * 0.35));
        key(l.scale, at, s, 'easeOut');
        key(l.scale, at + under, [s[0] * 1.08, s[1] * 1.08], 'easeInOut');
        key(l.scale, at + length, [0, 0], 'easeIn');
      });
    },
    slideIn: function (length, dx, dy) {
      var main = wavy.project.active;
      each(function (l, at) {
        var p = l.position.valueAt(at + length);
        key(l.position, at, [p[0] + dx * main.width, p[1] + dy * main.height], 'easeOut');
        key(l.position, at + length, p, 'easeIn');
      });
    },
    spinIn: function (length) {
      each(function (l, at) {
        var r = l.rotation.valueAt(at + length);
        var s = l.scale.valueAt(at + length);
        key(l.rotation, at, r - 180, 'easeOut');
        key(l.rotation, at + length, r, 'easeIn');
        key(l.scale, at, [0, 0], 'easeOut');
        key(l.scale, at + length, s, 'easeIn');
      });
    },
    bounce: function (length) {
      each(function (l, at) {
        var p = l.position.valueAt(at + length);
        var drop = Math.max(40, wavy.project.active.height * 0.18);
        var steps = [[0, -drop], [0.45, 0], [0.65, -drop * 0.3], [0.8, 0], [0.9, -drop * 0.08], [1, 0]];
        steps.forEach(function (s, i) {
          var frame = at + Math.round(s[0] * length);
          key(l.position, frame, [p[0], p[1] + s[1]], i % 2 ? 'easeIn' : 'easeOut');
        });
      });
    },
    float: function () {
      selected().forEach(function (l) { l.position.expression = 'wiggle(0.6, 14)'; });
    },
    shake: function () {
      selected().forEach(function (l) { l.position.expression = 'wiggle(14, 9)'; });
    },
    still: function () {
      selected().forEach(function (l) { l.position.expression = ''; });
    }
  };
})();
