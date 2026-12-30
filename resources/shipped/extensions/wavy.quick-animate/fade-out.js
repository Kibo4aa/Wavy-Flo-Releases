// Quick Animate: fades the selected layers out over 15 frames from the playhead.
#include "moves.js"
QuickAnimate.fadeOut(Number(wavy.settings.get('quickAnimate', 'length', 15)) || 15);
