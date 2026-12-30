// Quick Animate's panel (Window > Extensions > Quick Animate): a move for the
// selected layers with one press, from the playhead, as long as chosen.
#include "moves.js"
(function (panel) {
  panel.orientation = 'column';
  panel.alignChildren = ['fill', 'top'];
  panel.spacing = 6;
  var lengthRow = panel.add('group');
  lengthRow.orientation = 'row';
  lengthRow.add('statictext', undefined, 'Length');
  var lengths = [6, 10, 15, 20, 30, 45];
  var names = lengths.map(function (n) { return n + ' frames'; });
  var length = lengthRow.add('dropdownlist', undefined, names);
  length.selection = Math.max(0, lengths.indexOf(Number(wavy.settings.get('quickAnimate', 'length', 15))));
  length.onChange = function () { wavy.settings.set('quickAnimate', 'length', frames()); };
  function frames() { return lengths[length.selection ? length.selection.index : 2]; }
  function row(title, buttons) {
    var box = panel.add('panel', undefined, title);
    box.orientation = 'row';
    box.alignChildren = ['fill', 'center'];
    buttons.forEach(function (b) {
      var button = box.add('button', undefined, b[0]);
      button.helpTip = b[2] || '';
      button.onClick = b[1];
    });
  }
  row('In', [
    ['Fade', function () { QuickAnimate.fadeIn(frames()); }, 'Opacity from 0'],
    ['Pop', function () { QuickAnimate.popIn(frames()); }, 'Scale from 0, a little past, then settles'],
    ['Spin', function () { QuickAnimate.spinIn(frames()); }, 'Half a turn and scale from 0']
  ]);
  row('Slide In', [
    ['\u2190', function () { QuickAnimate.slideIn(frames(), 0.5, 0); }, 'From the right'],
    ['\u2192', function () { QuickAnimate.slideIn(frames(), -0.5, 0); }, 'From the left'],
    ['\u2191', function () { QuickAnimate.slideIn(frames(), 0, 0.5); }, 'From below'],
    ['\u2193', function () { QuickAnimate.slideIn(frames(), 0, -0.5); }, 'From above']
  ]);
  row('Out', [
    ['Fade', function () { QuickAnimate.fadeOut(frames()); }, 'Opacity to 0'],
    ['Pop', function () { QuickAnimate.popOut(frames()); }, 'A little bigger, then scale to 0']
  ]);
  row('Loop', [
    ['Bounce', function () { QuickAnimate.bounce(frames() * 2); }, 'Drops in and bounces to rest'],
    ['Float', function () { QuickAnimate.float(); }, 'A slow drift (an expression)'],
    ['Shake', function () { QuickAnimate.shake(); }, 'A quick jitter (an expression)'],
    ['Still', function () { QuickAnimate.still(); }, 'Takes Float or Shake off']
  ]);
  panel.layout.layout(true);
})(this);
