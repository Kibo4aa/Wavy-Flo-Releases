// Quick Animate: fades the selected layers in over 15 frames from the playhead.
#include "moves.js"
QuickAnimate.fadeIn(Number(wavy.settings.get('quickAnimate', 'length', 15)) || 15);
