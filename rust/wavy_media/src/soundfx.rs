//! Sound Effects (sound_effects.cpp): what a layer's sound goes through on its
//! way out -- its lows or highs cut, a hum taken out, its bass, middle and
//! treble, an echo, a room, a chorus, pan and width, a tremolo, lo-fi, a
//! compressor, limiter, noise gate or de-esser, a phaser, its pitch shifted or
//! wobbled, a robot voice, or the whole of it played backwards. Kept with the
//! layer as "soundEffects": [{"uid", "kind", "off", a value for each
//! parameter}], top first. A parameter animated keeps its keys in a curve of
//! its own among the layer's extra curves, "Sound/<uid>/<parameter>", and they
//! win over the value stored with the effect. The preview plays the same
//! samples a render writes, and the meters, beats and Audio Visualizer hear
//! them when they listen to everything that is heard.

use wavy_core::project::{Json, Layer, Object, Wtf8};

const RATE: f64 = 48000.0;
const PI: f64 = std::f64::consts::PI;
const TURN: f64 = 2.0 * PI;
/// Samples a parameter holds for before it is read again: under 1.4 ms, so a
/// keyed sweep moves smoothly.
const BLOCK: usize = 64;
/// The longest any effect is let ring when it starts afresh: 8 seconds.
const LONGEST_TAIL: i64 = 48000 * 8;

pub struct SoundParameter {
    pub id: &'static str,
    /// In the Audio panel, under the effect's own name.
    pub name: &'static str,
    /// In the timeline, where it stands alone ("Echo Time").
    pub row: &'static str,
    /// After the number: " Hz", " dB", " ms", "%", or nothing.
    pub unit: &'static str,
    pub minimum: f64,
    pub maximum: f64,
    pub initial: f64,
    pub decimals: usize,
    /// On or off, 1 or 0: a box rather than a number.
    pub toggle: bool,
    pub help: &'static str,
}

pub struct SoundEffectKind {
    pub id: &'static str,
    pub name: &'static str,
    pub help: &'static str,
    pub parameters: &'static [SoundParameter],
}

#[allow(clippy::too_many_arguments)]
const fn p(id: &'static str, name: &'static str, row: &'static str, unit: &'static str, minimum: f64, maximum: f64, initial: f64, decimals: usize, toggle: bool, help: &'static str) -> SoundParameter {
    SoundParameter { id, name, row, unit, minimum, maximum, initial, decimals, toggle, help }
}

/// Every kind, in the order the menus list them.
pub static KINDS: [SoundEffectKind; 18] = [
    SoundEffectKind {
        id: "cut",
        name: "Low and High Cut",
        help: "Takes away what lies below one pitch or above another: rumble and hum below, hiss above. Keyed, High Cut sweeping up opens a muffled intro out into the full song.",
        parameters: &[
            p("lowCut", "Low Cut", "Low Cut", " Hz", 20.0, 20000.0, 20.0, 0, false, "Below this is taken away. At 20 Hz, nothing is."),
            p("highCut", "High Cut", "High Cut", " Hz", 20.0, 20000.0, 20000.0, 0, false, "Above this is taken away. At 20000 Hz, nothing is."),
            p("resonance", "Resonance", "Cut Resonance", "", 0.5, 10.0, 0.71, 2, false, "How much each cut rings at its edge: 0.71 is smooth, higher sings there."),
            p("steep", "Steep", "Steep Cut", "", 0.0, 1.0, 0.0, 0, true, "Twice as steep: what is cut goes quiet faster."),
        ],
    },
    SoundEffectKind {
        id: "hum",
        name: "Hum Remover",
        help: "A steady hum taken out -- the mains at 50 Hz (60 Hz in the Americas) or a cable's ground loop -- with the buzz of its multiples, each in a narrow notch: the music between them is left as it was.",
        parameters: &[
            p("at", "Hum At", "Hum At", " Hz", 20.0, 400.0, 50.0, 1, false, "The hum's own pitch: 50 or 60 Hz from the mains, or wherever a cable sings."),
            p("multiples", "Multiples", "Hum Multiples", "", 1.0, 12.0, 6.0, 0, false, "How many go: 1 is the hum alone, 6 takes it and its multiples up to six times its pitch -- the buzz."),
            p("depth", "Depth", "Hum Depth", " dB", 0.0, 60.0, 40.0, 0, false, "How far each is turned down. At 0, nothing is."),
            p("width", "Width", "Hum Width", " Hz", 0.5, 20.0, 4.0, 1, false, "How wide each notch is: narrower leaves more of the music, wider catches a hum that wanders."),
        ],
    },
    SoundEffectKind {
        id: "eq",
        name: "Three-Band EQ",
        help: "Bass, middle and treble turned up or down, each about a pitch of its own.",
        parameters: &[
            p("bass", "Bass", "Bass", " dB", -24.0, 24.0, 0.0, 1, false, "Below Bass Below: up, or down."),
            p("bassBelow", "Bass Below", "Bass Below", " Hz", 30.0, 500.0, 120.0, 0, false, "Where the bass ends."),
            p("middle", "Middle", "Middle", " dB", -24.0, 24.0, 0.0, 1, false, "Around Middle At: up, or down. A few dB up brings a voice forward."),
            p("middleAt", "Middle At", "Middle At", " Hz", 200.0, 8000.0, 1000.0, 0, false, "The middle's own pitch."),
            p("middleWidth", "Middle Width", "Middle Width", " oct", 0.2, 4.0, 1.5, 2, false, "How many octaves the middle reaches across."),
            p("treble", "Treble", "Treble", " dB", -24.0, 24.0, 0.0, 1, false, "Above Treble Above: up, or down."),
            p("trebleAbove", "Treble Above", "Treble Above", " Hz", 1500.0, 16000.0, 6000.0, 0, false, "Where the treble starts."),
        ],
    },
    SoundEffectKind {
        id: "compressor",
        name: "Compressor",
        help: "Loud parts turned down toward the quiet ones: an even, close voice, or a song that sits still under the picture. Makeup brings it all back up.",
        parameters: &[
            p("threshold", "Threshold", "Compressor Threshold", " dB", -60.0, 0.0, -24.0, 1, false, "Above this, the sound is turned down."),
            p("ratio", "Ratio", "Compressor Ratio", ":1", 1.0, 20.0, 4.0, 1, false, "How far: at 4, a sound 8 dB over the threshold comes out 2 dB over. At 1, nothing is."),
            p("attack", "Attack", "Compressor Attack", " ms", 0.1, 200.0, 10.0, 1, false, "How fast it turns a loud sound down: longer lets the start of each hit through."),
            p("release", "Release", "Compressor Release", " ms", 5.0, 2000.0, 150.0, 0, false, "How fast it lets go once the sound is quieter."),
            p("makeup", "Makeup", "Compressor Makeup", " dB", 0.0, 24.0, 0.0, 1, false, "Turned up by this afterwards."),
        ],
    },
    SoundEffectKind {
        id: "limiter",
        name: "Limiter",
        help: "Never louder than the Ceiling: no clipping in the render, however loud the song is pushed.",
        parameters: &[
            p("ceiling", "Ceiling", "Limiter Ceiling", " dB", -24.0, 0.0, -1.0, 1, false, "The loudest it ever is."),
            p("push", "Push", "Limiter Push", " dB", 0.0, 24.0, 0.0, 1, false, "Turned up by this first: louder all through, never past the Ceiling."),
            p("release", "Release", "Limiter Release", " ms", 1.0, 1000.0, 80.0, 0, false, "How fast it lets go after a peak."),
        ],
    },
    SoundEffectKind {
        id: "gate",
        name: "Noise Gate",
        help: "Quiet parts turned off: the hum, hiss or room between words and notes goes silent.",
        parameters: &[
            p("threshold", "Threshold", "Gate Threshold", " dB", -100.0, 0.0, -50.0, 1, false, "Below this, it closes."),
            p("closedAt", "Closed At", "Gate Closed At", " dB", -100.0, 0.0, -100.0, 0, false, "How far it turns the sound down while closed: -100 is silence, 0 never closes."),
            p("attack", "Attack", "Gate Attack", " ms", 0.05, 50.0, 1.0, 2, false, "How fast it opens."),
            p("hold", "Hold", "Gate Hold", " ms", 0.0, 2000.0, 50.0, 0, false, "How long it stays open once the sound drops."),
            p("release", "Release", "Gate Release", " ms", 5.0, 2000.0, 100.0, 0, false, "How fast it closes after that."),
        ],
    },
    SoundEffectKind {
        id: "deess",
        name: "De-Esser",
        help: "Sharp S and SH sounds in a voice turned down as they come, and nothing else: a close microphone's hissing sibilants softened, the voice under them left as it was.",
        parameters: &[
            p("threshold", "Threshold", "De-Esser Threshold", " dB", -60.0, 0.0, -30.0, 1, false, "Highs louder than this, above Above, are turned down: lower catches softer S sounds."),
            p("above", "Above", "De-Esser Above", " Hz", 2000.0, 12000.0, 5000.0, 0, false, "Where S sounds start: about 4000 Hz for a deep voice, 7000 Hz for a high one."),
            p("most", "Turn Down", "De-Esser Turn Down", " dB", 0.0, 24.0, 10.0, 1, false, "How far they are turned down at most. At 0, nothing is."),
            p("hearOnly", "Hear What Goes", "De-Esser Hear What Goes", "", 0.0, 1.0, 0.0, 0, true, "Only what is taken away is heard: the S sounds alone, once Above and Threshold are right."),
        ],
    },
    SoundEffectKind {
        id: "echo",
        name: "Echo",
        help: "The sound again a moment later, and again, fainter each time.",
        parameters: &[
            p("time", "Time", "Echo Time", " ms", 10.0, 3000.0, 350.0, 0, false, "How long after the sound each echo comes."),
            p("feedback", "Repeats", "Echo Repeats", "%", 0.0, 95.0, 35.0, 0, false, "How much of each echo echoes again: 0 is one echo, near 95 they go on and on."),
            p("level", "Echo Level", "Echo Level", "%", 0.0, 100.0, 40.0, 0, false, "How loud the echoes are beside the sound itself."),
            p("darken", "Darken", "Echo Darken", "%", 0.0, 100.0, 30.0, 0, false, "Each echo duller than the one before, as in a real space."),
            p("pingPong", "Ping-Pong", "Ping-Pong", "", 0.0, 1.0, 0.0, 0, true, "The echoes go from one side to the other."),
        ],
    },
    SoundEffectKind {
        id: "room",
        name: "Room",
        help: "The sound in a space: a small room ringing briefly, or a hall that goes on.",
        parameters: &[
            p("size", "Size", "Room Size", "%", 0.0, 100.0, 60.0, 0, false, "From a small room to a hall: how long it rings."),
            p("damping", "Damping", "Room Damping", "%", 0.0, 100.0, 50.0, 0, false, "Soft walls: the ringing loses its highs sooner."),
            p("preDelay", "Pre-Delay", "Room Pre-Delay", " ms", 0.0, 250.0, 20.0, 0, false, "A pause before the room answers: a bigger space."),
            p("width", "Width", "Room Width", "%", 0.0, 100.0, 100.0, 0, false, "How wide the room sounds: 0 is the middle only."),
            p("mix", "Mix", "Room Mix", "%", 0.0, 100.0, 30.0, 0, false, "How much of the room is heard beside the sound."),
        ],
    },
    SoundEffectKind {
        id: "chorus",
        name: "Chorus",
        help: "A copy a little behind the sound, swaying: a thicker, shimmering sound -- or with a short delay and feedback, a sweeping whoosh.",
        parameters: &[
            p("rate", "Rate", "Chorus Rate", " Hz", 0.05, 10.0, 0.8, 2, false, "How fast it sways."),
            p("depth", "Depth", "Chorus Depth", " ms", 0.0, 15.0, 3.0, 1, false, "How far it sways."),
            p("delay", "Delay", "Chorus Delay", " ms", 0.5, 40.0, 15.0, 1, false, "How far behind the copy follows: under 5 ms with Feedback, it whooshes."),
            p("feedback", "Feedback", "Chorus Feedback", "%", -95.0, 95.0, 0.0, 0, false, "The copy fed back into itself: a metallic ring."),
            p("mix", "Mix", "Chorus Mix", "%", 0.0, 100.0, 50.0, 0, false, "How much of the swaying copy is heard."),
        ],
    },
    SoundEffectKind {
        id: "phaser",
        name: "Phaser",
        help: "Notches sweeping up and down the sound: a swirling, jet-like sweep.",
        parameters: &[
            p("rate", "Rate", "Phaser Rate", " Hz", 0.02, 10.0, 0.5, 2, false, "How fast it sweeps."),
            p("depth", "Depth", "Phaser Depth", "%", 0.0, 100.0, 70.0, 0, false, "How far up it sweeps: five octaves at 100."),
            p("lowest", "Lowest", "Phaser Lowest", " Hz", 50.0, 2000.0, 200.0, 0, false, "Where the sweep starts."),
            p("feedback", "Feedback", "Phaser Feedback", "%", -95.0, 95.0, 40.0, 0, false, "Sharper, ringing notches."),
            p("mix", "Mix", "Phaser Mix", "%", 0.0, 100.0, 100.0, 0, false, "How deep the notches are: 100 cuts right through, 0 leaves the sound as it is."),
        ],
    },
    SoundEffectKind {
        id: "pan",
        name: "Pan and Width",
        help: "Where the sound sits between left and right, and how wide it spreads.",
        parameters: &[
            p("pan", "Pan", "Pan", "", -100.0, 100.0, 0.0, 0, false, "Left (-100) to right (100)."),
            p("width", "Width", "Stereo Width", "%", 0.0, 200.0, 100.0, 0, false, "0 is one voice in the middle; past 100 spreads the sides further apart."),
            p("swap", "Swap Sides", "Swap Sides", "", 0.0, 1.0, 0.0, 0, true, "Left and right change places."),
        ],
    },
    SoundEffectKind {
        id: "tremolo",
        name: "Tremolo",
        help: "The sound swelling and dipping, over and over.",
        parameters: &[
            p("rate", "Rate", "Tremolo Rate", " Hz", 0.1, 20.0, 5.0, 2, false, "How many times a second it dips."),
            p("depth", "Depth", "Tremolo Depth", "%", 0.0, 100.0, 50.0, 0, false, "How far it dips: 100 to silence."),
            p("chop", "Chop", "Tremolo Chop", "", 0.0, 1.0, 0.0, 0, true, "On and off rather than a smooth swell: a gate."),
            p("stereo", "Side to Side", "Side to Side", "", 0.0, 1.0, 0.0, 0, true, "One side dips as the other swells: the sound swings across."),
        ],
    },
    SoundEffectKind {
        id: "lofi",
        name: "Lo-Fi",
        help: "A rougher, older sound: fewer bits, a lower rate, pushed until it breaks up -- a phone, a game console, a worn tape.",
        parameters: &[
            p("bits", "Bits", "Lo-Fi Bits", "", 1.0, 16.0, 8.0, 0, false, "Fewer bits, rougher steps: 16 is the sound as it is."),
            p("hold", "Rate Divide", "Rate Divide", "x", 1.0, 64.0, 4.0, 0, false, "Each sample held this many times: a lower, gritty rate."),
            p("drive", "Drive", "Drive", "%", 0.0, 100.0, 0.0, 0, false, "Pushed until it breaks up."),
            p("mix", "Mix", "Lo-Fi Mix", "%", 0.0, 100.0, 100.0, 0, false, "How much of the lo-fi sound is heard."),
        ],
    },
    SoundEffectKind {
        id: "pitch",
        name: "Pitch Shift",
        help: "Higher or lower without going faster or slower: a small voice, a deep one, or a harmony a fifth above.",
        parameters: &[
            p("pitch", "Pitch", "Pitch Shift", " st", -24.0, 24.0, 4.0, 2, false, "In semitones: 12 is an octave up, -12 an octave down, 7 a fifth up."),
            p("mix", "Mix", "Pitch Shift Mix", "%", 0.0, 100.0, 100.0, 0, false, "How much of the shifted sound is heard: below 100 the sound itself is heard with it."),
        ],
    },
    SoundEffectKind {
        id: "vibrato",
        name: "Vibrato",
        help: "The pitch wobbling up and down around where it is, like a held, singing note.",
        parameters: &[
            p("rate", "Rate", "Vibrato Rate", " Hz", 1.0, 15.0, 5.5, 2, false, "How many times a second it wobbles."),
            p("depth", "Depth", "Vibrato Depth", " cents", 0.0, 100.0, 30.0, 0, false, "How far above and below it goes: 100 cents is a semitone."),
        ],
    },
    SoundEffectKind {
        id: "robot",
        name: "Robot Voice",
        help: "The sound times a steady tone: a metallic robot voice at a low Tone, a ringing bell-like one higher up.",
        parameters: &[
            p("tone", "Tone", "Robot Tone", " Hz", 10.0, 2000.0, 60.0, 0, false, "30 to 80 Hz is a robot; higher rings."),
            p("mix", "Mix", "Robot Mix", "%", 0.0, 100.0, 100.0, 0, false, "How much of the robot is heard."),
        ],
    },
    SoundEffectKind {
        id: "backwards",
        name: "Play Backwards",
        help: "The layer's sound from its end to its start: a cymbal swelling into the hit, a voice turned round. Where it sits among the others does not matter: the sound is turned round first.",
        parameters: &[],
    },
];

pub fn kind(id: &str) -> Option<&'static SoundEffectKind> {
    KINDS.iter().find(|k| k.id == id)
}

impl SoundEffectKind {
    pub fn parameter(&self, id: &str) -> Option<&'static SoundParameter> {
        self.parameters.iter().find(|p| p.id == id)
    }
}

/// The curve an animated parameter keeps its keys in.
pub fn curve_id(uid: &str, parameter: &str) -> Wtf8 {
    Wtf8::from(format!("Sound/{uid}/{parameter}"))
}

/// The layer's sound effects, top first.
pub fn effects(l: &Layer) -> &[Json] {
    l.extra.get("soundEffects").and_then(Json::as_array).unwrap_or(&[])
}

fn text_of(effect: &Object, key: &str) -> String {
    effect.text(key).to_string()
}

fn is_off(effect: &Object) -> bool {
    effect.bool_or("off", false)
}

/// The name a timeline row gives such a curve ("Echo Time", "Echo 2 Time" for
/// a second echo), or nothing when `curve` is not one of this layer's.
pub fn curve_name(l: &Layer, curve: &str) -> Option<String> {
    let mut parts = curve.strip_prefix("Sound/")?.split('/');
    let (uid, parameter) = (parts.next()?, parts.next()?);
    for value in effects(l) {
        let Some(effect) = value.as_object() else { continue };
        let id = text_of(effect, "kind");
        let Some(about) = kind(&id) else { continue };
        if text_of(effect, "uid") != uid {
            continue;
        }
        let p = about.parameter(parameter)?;
        // A second effect of the same kind says which it is: "Echo 2 Time".
        let (mut same, mut of_kind) = (0, 0);
        for other in effects(l) {
            let Some(o) = other.as_object() else { continue };
            if text_of(o, "kind") == id {
                same += 1;
            }
            if text_of(o, "uid") == uid {
                break;
            }
        }
        for other in effects(l) {
            if other.as_object().is_some_and(|o| text_of(o, "kind") == id) {
                of_kind += 1;
            }
        }
        return Some(if of_kind <= 1 { p.row.to_string() } else { format!("{} {same} {}", about.name, p.name) });
    }
    None
}

/// Whether the layer's sound goes through an effect that is on.
pub fn has_sound_effects(l: &Layer) -> bool {
    effects(l).iter().filter_map(Json::as_object).any(|e| !is_off(e) && kind(&text_of(e, "kind")).is_some())
}

/// The value kept with the effect, where it starts when none.
fn stored_value(effect: &Object, p: &SoundParameter) -> f64 {
    let value = match effect.get(p.id) {
        Some(Json::Bool(b)) => f64::from(u8::from(*b)),
        Some(v) => v.to_double(p.initial),
        None => p.initial,
    };
    if value.is_finite() {
        value.clamp(p.minimum, p.maximum)
    } else {
        p.initial
    }
}

fn keyed_value(l: &Layer, curve: usize, p: &SoundParameter, layer_frame: f64) -> f64 {
    let value = l.at(curve).map_or(p.initial, |c| c.keyed_at(layer_frame));
    if value.is_finite() {
        value.clamp(p.minimum, p.maximum)
    } else {
        p.initial
    }
}

/// A parameter at a layer frame: its keys when it is animated, the value kept
/// with the effect when not, where it starts when neither. Keys alone are read
/// (no expression): sound is made away from the interface thread.
pub fn effect_value(l: &Layer, effect: &Object, p: &SoundParameter, layer_frame: f64) -> f64 {
    match l.find_extra(&curve_id(&text_of(effect, "uid"), p.id)) {
        Some(curve) => keyed_value(l, curve, p, layer_frame),
        None => stored_value(effect, p),
    }
}

/// A new effect of kind `id` for this layer: a uid of its own, values at their
/// starts.
pub fn new_effect(l: &Layer, id: &str) -> Option<Object> {
    let about = kind(id)?;
    let mut uid = 1;
    while effects(l).iter().any(|v| v.as_object().is_some_and(|o| text_of(o, "uid") == uid.to_string())) {
        uid += 1;
    }
    let mut effect = Object::new();
    effect.insert("uid", Json::String(Wtf8::from(uid.to_string())));
    effect.insert("kind", Json::String(Wtf8::from(id)));
    for p in about.parameters {
        effect.insert(p.id, Json::Double(p.initial));
    }
    Some(effect)
}

/// What the layer's sound effects add to anything kept by what it sounds
/// like: which are on, in what order, their values and their keys.
pub fn hash_effects(l: &Layer, into: &mut impl std::hash::Hasher) {
    let list = effects(l);
    if list.is_empty() {
        return;
    }
    into.write(format!("{list:?}").as_bytes());
    for (id, curve) in l.extra_curve_ids.iter().zip(&l.extra_curves) {
        let name = id.to_string();
        if !name.starts_with("Sound/") {
            continue;
        }
        into.write(name.as_bytes());
        into.write_u64(curve.base.to_bits());
        into.write_usize(curve.keys.len());
        for k in curve.keys.keys() {
            for v in [k.frame, k.value].into_iter().chain(k.curve.iter().copied()) {
                into.write_u64(v.to_bits());
            }
            into.write(format!("{:?}", k.ease).as_bytes());
            into.write_u8(u8::from(k.custom) | (u8::from(k.absolute) << 1));
        }
    }
}

/// qRound64.
fn round64(d: f64) -> i64 {
    if d >= 0.0 {
        (d + 0.5) as i64
    } else {
        (d - 0.5) as i64
    }
}

/// The layer's own span, in composition samples.
fn span(l: &Layer, fps: i32) -> (i64, i64) {
    let fps = f64::from(fps.max(1));
    (round64(l.start * RATE / fps), round64((l.start + l.duration) * RATE / fps))
}

/// A layer's own sound read straight (not remapped) from decoded 48 kHz stereo
/// `pcm`, added into `into`: as a render reads it.
pub fn add_straight_sound(pcm: &[i16], l: &Layer, fps: i32, first: i64, count: i64, into: &mut [i64]) {
    let pcm_frames = (pcm.len() / 2) as i64;
    if pcm_frames <= 0 || count <= 0 {
        return;
    }
    let (span_start, span_stop) = span(l, fps);
    let (from, until) = (first.max(span_start), (first + count).min(span_stop));
    if from >= until {
        return;
    }
    let offset = round64(l.source_offset_ms * 48.0) + (from - span_start);
    let (lowest, past) = ((-offset).max(0), (until - from).min(pcm_frames - offset));
    for n in lowest..past {
        let out = ((from - first + n) * 2) as usize;
        let source = ((offset + n) * 2) as usize;
        into[out] += i64::from(pcm[source]);
        into[out + 1] += i64::from(pcm[source + 1]);
    }
}

// ---- Filters ---------------------------------------------------------------------------------

fn quiet(v: f64) -> f64 {
    if v.abs() < 1e-30 {
        0.0
    } else {
        v
    }
}

/// A two-pole filter, one state per side, worked out as the Audio EQ Cookbook
/// has it.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: [f64; 2],
    x2: [f64; 2],
    y1: [f64; 2],
    y2: [f64; 2],
}

impl Default for Biquad {
    fn default() -> Biquad {
        Biquad { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, x1: [0.0; 2], x2: [0.0; 2], y1: [0.0; 2], y2: [0.0; 2] }
    }
}

impl Biquad {
    fn run(&mut self, side: usize, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1[side] + self.b2 * self.x2[side] - self.a1 * self.y1[side] - self.a2 * self.y2[side];
        self.x2[side] = self.x1[side];
        self.x1[side] = x;
        self.y2[side] = self.y1[side];
        self.y1[side] = quiet(y);
        y
    }

    fn take(&mut self, c0: f64, c1: f64, c2: f64, d0: f64, d1: f64, d2: f64) {
        self.b0 = c0 / d0;
        self.b1 = c1 / d0;
        self.b2 = c2 / d0;
        self.a1 = d1 / d0;
        self.a2 = d2 / d0;
    }

    fn omega(hertz: f64) -> f64 {
        TURN * hertz.clamp(10.0, RATE * 0.45) / RATE
    }

    fn low_pass(&mut self, hertz: f64, q: f64) {
        let w = Self::omega(hertz);
        let (c, alpha) = (w.cos(), w.sin() / (2.0 * q));
        self.take((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha);
    }

    fn high_pass(&mut self, hertz: f64, q: f64) {
        let w = Self::omega(hertz);
        let (c, alpha) = (w.cos(), w.sin() / (2.0 * q));
        self.take((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha);
    }

    /// What lies around `hertz` alone, at its own level there (0 dB at the
    /// peak).
    fn band_pass(&mut self, hertz: f64, q: f64) {
        let w = Self::omega(hertz);
        let alpha = w.sin() / (2.0 * q);
        self.take(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * w.cos(), 1.0 - alpha);
    }

    fn peak(&mut self, hertz: f64, decibels: f64, octaves: f64) {
        let w = Self::omega(hertz);
        let (c, sine) = (w.cos(), w.sin());
        let gain = 10f64.powf(decibels / 40.0);
        let alpha = sine * (2f64.ln() / 2.0 * octaves * w / sine).sinh();
        self.take(1.0 + alpha * gain, -2.0 * c, 1.0 - alpha * gain, 1.0 + alpha / gain, -2.0 * c, 1.0 - alpha / gain);
    }

    /// Shelves with a slope of 1.
    fn low_shelf(&mut self, hertz: f64, decibels: f64) {
        let w = Self::omega(hertz);
        let (c, sine) = (w.cos(), w.sin());
        let g = 10f64.powf(decibels / 40.0);
        let root = 2.0 * g.sqrt() * sine / 2.0 * 2f64.sqrt();
        self.take(
            g * ((g + 1.0) - (g - 1.0) * c + root),
            2.0 * g * ((g - 1.0) - (g + 1.0) * c),
            g * ((g + 1.0) - (g - 1.0) * c - root),
            (g + 1.0) + (g - 1.0) * c + root,
            -2.0 * ((g - 1.0) + (g + 1.0) * c),
            (g + 1.0) + (g - 1.0) * c - root,
        );
    }

    fn high_shelf(&mut self, hertz: f64, decibels: f64) {
        let w = Self::omega(hertz);
        self.high_shelf_at(w.cos(), w.sin(), decibels);
    }

    /// The same with the cosine and sine of its omega() worked out already: a
    /// shelf whose level moves sample by sample.
    fn high_shelf_at(&mut self, c: f64, sine: f64, decibels: f64) {
        let g = 10f64.powf(decibels / 40.0);
        let root = 2.0 * g.sqrt() * sine / 2.0 * 2f64.sqrt();
        self.take(
            g * ((g + 1.0) + (g - 1.0) * c + root),
            -2.0 * g * ((g - 1.0) + (g + 1.0) * c),
            g * ((g + 1.0) + (g - 1.0) * c - root),
            (g + 1.0) - (g - 1.0) * c + root,
            2.0 * ((g - 1.0) - (g + 1.0) * c),
            (g + 1.0) - (g - 1.0) * c - root,
        );
    }
}

/// How many times something that keeps `share` of itself each time goes round
/// before it is a thousandth (60 dB down).
fn rounds_to_fade(share: f64) -> f64 {
    let share = share.abs();
    if share < 0.01 {
        return 1.0;
    }
    if share >= 0.999 {
        return 1e6;
    }
    (0.001f64.ln() / share.ln()).ceil()
}

/// A tail no longer than the longest.
fn held_tail(samples: f64) -> i64 {
    samples.min(LONGEST_TAIL as f64) as i64
}

// ---- The effects -----------------------------------------------------------------------------

/// One effect's own state. `v` are its parameters where the block starts;
/// `from` counts samples from the layer's start.
trait Processor: Send {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], from: i64);
    /// How long it rings on after the sound stops, at these values, in samples.
    fn tail(&self, v: &[f64]) -> i64;
    /// Where a swaying effect is in its sway (radians); its Rate is parameter 0.
    fn phase(&mut self) -> Option<&mut f64> {
        None
    }
}

#[derive(Default)]
struct Cut {
    low_a: Biquad,
    low_b: Biquad,
    high_a: Biquad,
    high_b: Biquad,
}

impl Processor for Cut {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (low, high, q) = (v[0], v[1], v[2].max(0.1));
        let (steep, low_on, high_on) = (v[3] >= 0.5, low > 20.5, high < 19999.5);
        if steep {
            // Two at once, as a fourth-order Butterworth pairs them; Resonance
            // lifts the second.
            self.low_a.high_pass(low, 0.5412);
            self.low_b.high_pass(low, 1.3066 * q / 0.7071);
            self.high_a.low_pass(high, 0.5412);
            self.high_b.low_pass(high, 1.3066 * q / 0.7071);
        } else {
            self.low_a.high_pass(low, q);
            self.high_a.low_pass(high, q);
        }
        for i in 0..left.len() {
            for side in 0..2 {
                let x = if side == 1 { &mut right[i] } else { &mut left[i] };
                let mut cut = self.low_a.run(side, *x);
                if steep {
                    cut = self.low_b.run(side, cut);
                }
                let after_low = if low_on { cut } else { *x };
                let mut topped = self.high_a.run(side, after_low);
                if steep {
                    topped = self.high_b.run(side, topped);
                }
                *x = if high_on { topped } else { after_low };
            }
        }
    }

    fn tail(&self, v: &[f64]) -> i64 {
        if v[2] > 3.0 {
            12000
        } else {
            2400
        }
    }
}

/// A steady hum and its multiples taken out one after another, each in a notch
/// Width hertz wide: what lies around its pitch, read by a band-pass, taken
/// away down to Depth -- the rest left as it was.
#[derive(Default)]
struct Hum {
    bands: [Biquad; 12],
}

impl Processor for Hum {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (pitch, width) = (v[0].clamp(20.0, 400.0), v[3].clamp(0.5, 20.0));
        let multiples = v[1].clamp(1.0, 12.0).round() as usize;
        let taken = 1.0 - 10f64.powf(-v[2].clamp(0.0, 60.0) / 20.0);
        let mut used = 0;
        while used < multiples && (pitch * (used + 1) as f64) < RATE * 0.45 {
            let hertz = pitch * (used + 1) as f64;
            self.bands[used].band_pass(hertz, hertz / width);
            used += 1;
        }
        for i in 0..left.len() {
            for side in 0..2 {
                let x = if side == 1 { &mut right[i] } else { &mut left[i] };
                let mut y = *x;
                for band in &mut self.bands[..used] {
                    y -= taken * band.run(side, y);
                }
                // Depth 0 takes nothing: the sound exactly as it was.
                if taken > 0.0 {
                    *x = y;
                }
            }
        }
    }

    /// A notch rings for about 1 / (pi Width) seconds a time: 60 dB in seven.
    fn tail(&self, v: &[f64]) -> i64 {
        held_tail(7.0 * RATE / (PI * v[3].clamp(0.5, 20.0))) + BLOCK as i64
    }
}

#[derive(Default)]
struct Eq {
    bass: Biquad,
    middle: Biquad,
    treble: Biquad,
}

impl Processor for Eq {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        self.bass.low_shelf(v[1], v[0]);
        self.middle.peak(v[3], v[2], v[4].max(0.05));
        self.treble.high_shelf(v[6], v[5]);
        // A band at 0 dB leaves the sound exactly as it was.
        let (bass_on, middle_on, treble_on) = (v[0].abs() >= 0.01, v[2].abs() >= 0.01, v[5].abs() >= 0.01);
        for i in 0..left.len() {
            for side in 0..2 {
                let x = if side == 1 { &mut right[i] } else { &mut left[i] };
                let shelved = self.bass.run(side, *x);
                let after_bass = if bass_on { shelved } else { *x };
                let peaked = self.middle.run(side, after_bass);
                let after_middle = if middle_on { peaked } else { after_bass };
                let topped = self.treble.run(side, after_middle);
                *x = if treble_on { topped } else { after_middle };
            }
        }
    }

    fn tail(&self, _v: &[f64]) -> i64 {
        4800
    }
}

/// 5.4 s: past the longest Time.
const ECHO_LINE: usize = 1 << 18;

struct Echo {
    line_left: Vec<f64>,
    line_right: Vec<f64>,
    write: usize,
    /// In samples, easing toward Time so a keyed Time glides.
    delay: f64,
    dull_left: f64,
    dull_right: f64,
}

impl Default for Echo {
    fn default() -> Echo {
        Echo { line_left: vec![0.0; ECHO_LINE], line_right: vec![0.0; ECHO_LINE], write: 0, delay: -1.0, dull_left: 0.0, dull_right: 0.0 }
    }
}

impl Processor for Echo {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let target = v[0].clamp(10.0, 3000.0) * RATE / 1000.0;
        let (again, level) = (v[1].clamp(0.0, 95.0) / 100.0, v[2].clamp(0.0, 100.0) / 100.0);
        let keep = 1.0 - v[3].clamp(0.0, 100.0) / 100.0 * 0.85;
        let ping_pong = v[4] >= 0.5;
        if self.delay < 0.0 {
            self.delay = target;
        }
        for i in 0..left.len() {
            self.delay += (target - self.delay) * 0.0005;
            let back = self.write as f64 + ECHO_LINE as f64 - self.delay;
            let whole = back as usize;
            let part = back - whole as f64;
            let (older, newer) = (whole & (ECHO_LINE - 1), (whole + 1) & (ECHO_LINE - 1));
            let heard_left = self.line_left[older] + (self.line_left[newer] - self.line_left[older]) * part;
            let heard_right = self.line_right[older] + (self.line_right[newer] - self.line_right[older]) * part;
            self.dull_left = quiet(self.dull_left + (heard_left - self.dull_left) * keep);
            self.dull_right = quiet(self.dull_right + (heard_right - self.dull_right) * keep);
            let (dry_left, dry_right) = (left[i], right[i]);
            if ping_pong {
                // The first echo on the left, the next on the right, and so on.
                self.line_left[self.write] = (dry_left + dry_right) * 0.5 + again * self.dull_right;
                self.line_right[self.write] = again * self.dull_left;
            } else {
                self.line_left[self.write] = dry_left + again * self.dull_left;
                self.line_right[self.write] = dry_right + again * self.dull_right;
            }
            left[i] = dry_left + level * self.dull_left;
            right[i] = dry_right + level * self.dull_right;
            self.write = (self.write + 1) & (ECHO_LINE - 1);
        }
    }

    fn tail(&self, v: &[f64]) -> i64 {
        if v[2] <= 0.0 {
            return 0;
        }
        let once = v[0].clamp(10.0, 3000.0) * RATE / 1000.0;
        held_tail(once * (rounds_to_fade(v[1].clamp(0.0, 95.0) / 100.0) + 1.0))
    }
}

#[derive(Default, Clone)]
struct Comb {
    line: Vec<f64>,
    pos: usize,
    store: f64,
}

#[derive(Default, Clone)]
struct Pass {
    line: Vec<f64>,
    pos: usize,
}

/// The room: eight combs side by side and four all-passes after them, each
/// side tuned a little apart (the structure of the public-domain Freeverb).
struct Room {
    combs: [[Comb; 8]; 2],
    passes: [[Pass; 4]; 2],
    before: Vec<f64>,
    before_pos: usize,
}

impl Default for Room {
    fn default() -> Room {
        const COMB: [i32; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        const PASS: [i32; 4] = [556, 441, 341, 225];
        let length = |tuning: i32, side: usize| (f64::from(tuning + side as i32 * 23) * RATE / 44100.0).round() as usize;
        let combs = std::array::from_fn(|side| std::array::from_fn(|k| Comb { line: vec![0.0; length(COMB[k], side)], pos: 0, store: 0.0 }));
        let passes = std::array::from_fn(|side| std::array::from_fn(|k| Pass { line: vec![0.0; length(PASS[k], side)], pos: 0 }));
        Room { combs, passes, before: vec![0.0; (RATE * 0.25) as usize + 2], before_pos: 0 }
    }
}

impl Processor for Room {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (size, damp) = (v[0].clamp(0.0, 100.0) / 100.0, v[1].clamp(0.0, 100.0) / 100.0 * 0.4);
        let pause = (v[2].clamp(0.0, 250.0) * RATE / 1000.0).round() as usize;
        let (width, mix) = (v[3].clamp(0.0, 100.0) / 100.0, v[4].clamp(0.0, 100.0) / 100.0);
        let feedback = 0.7 + 0.28 * size;
        let (same_side, other_side) = (width / 2.0 + 0.5, (1.0 - width) / 2.0);
        let (dry_gain, room_gain) = (1.0 - 0.5 * mix, 2.0 * mix);
        let held = self.before.len();
        for i in 0..left.len() {
            let (dry_left, dry_right) = (left[i], right[i]);
            self.before[self.before_pos] = (dry_left + dry_right) * 0.015;
            let feed = self.before[(self.before_pos + held - pause) % held];
            self.before_pos = (self.before_pos + 1) % held;
            let mut heard = [0.0f64; 2];
            for side in 0..2 {
                let mut sum = 0.0;
                for comb in &mut self.combs[side] {
                    let y = comb.line[comb.pos];
                    comb.store = quiet(y * (1.0 - damp) + comb.store * damp);
                    comb.line[comb.pos] = feed + comb.store * feedback;
                    comb.pos += 1;
                    if comb.pos == comb.line.len() {
                        comb.pos = 0;
                    }
                    sum += y;
                }
                for pass in &mut self.passes[side] {
                    let held = pass.line[pass.pos];
                    pass.line[pass.pos] = quiet(sum + held * 0.5);
                    pass.pos += 1;
                    if pass.pos == pass.line.len() {
                        pass.pos = 0;
                    }
                    sum = held - sum;
                }
                heard[side] = sum;
            }
            if mix <= 0.0 {
                continue;
            }
            left[i] = dry_left * dry_gain + (heard[0] * same_side + heard[1] * other_side) * room_gain;
            right[i] = dry_right * dry_gain + (heard[1] * same_side + heard[0] * other_side) * room_gain;
        }
    }

    fn tail(&self, v: &[f64]) -> i64 {
        if v[4] <= 0.0 {
            return 0;
        }
        let feedback = 0.7 + 0.28 * v[0].clamp(0.0, 100.0) / 100.0;
        let longest = 1617.0 * RATE / 44100.0 + 23.0;
        held_tail(longest * rounds_to_fade(feedback) + v[2].clamp(0.0, 250.0) * RATE / 1000.0)
    }
}

/// 85 ms: past the longest Delay and Depth together.
const CHORUS_LINE: usize = 4096;

struct Chorus {
    line: [Vec<f64>; 2],
    write: usize,
    phase: f64,
}

impl Default for Chorus {
    fn default() -> Chorus {
        Chorus { line: [vec![0.0; CHORUS_LINE], vec![0.0; CHORUS_LINE]], write: 0, phase: 0.0 }
    }
}

impl Processor for Chorus {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (rate, depth) = (v[0].clamp(0.05, 10.0), v[1].clamp(0.0, 15.0) * RATE / 1000.0);
        let delay = v[2].clamp(0.5, 40.0) * RATE / 1000.0;
        let (again, mix) = (v[3].clamp(-95.0, 95.0) / 100.0, v[4].clamp(0.0, 100.0) / 100.0);
        let step = TURN * rate / RATE;
        for i in 0..left.len() {
            // The two sides sway a quarter turn apart: wider.
            let sway = [self.phase.sin(), (self.phase + PI / 2.0).sin()];
            for side in 0..2 {
                let line = &mut self.line[side];
                let back = self.write as f64 + CHORUS_LINE as f64 - (delay + depth * (0.5 + 0.5 * sway[side]));
                let whole = back as usize;
                let part = back - whole as f64;
                let (older, newer) = (line[whole & (CHORUS_LINE - 1)], line[(whole + 1) & (CHORUS_LINE - 1)]);
                let heard = older + (newer - older) * part;
                let x = if side == 1 { &mut right[i] } else { &mut left[i] };
                let dry = *x;
                line[self.write] = quiet(dry + again * heard);
                if mix > 0.0 {
                    *x = dry * (1.0 - 0.5 * mix) + heard * 0.5 * mix;
                }
            }
            self.write = (self.write + 1) & (CHORUS_LINE - 1);
            self.phase += step;
            if self.phase >= TURN {
                self.phase -= TURN;
            }
        }
    }

    fn tail(&self, v: &[f64]) -> i64 {
        if v[4] <= 0.0 {
            return 64;
        }
        let reach = (v[2].clamp(0.5, 40.0) + v[1].clamp(0.0, 15.0)) * RATE / 1000.0;
        held_tail(reach * rounds_to_fade(v[3].clamp(-95.0, 95.0) / 100.0) + 64.0)
    }

    fn phase(&mut self) -> Option<&mut f64> {
        Some(&mut self.phase)
    }
}

struct Pan {
    last_left: f64,
    last_right: f64,
    last_width: f64,
}

impl Default for Pan {
    fn default() -> Pan {
        Pan { last_left: -1.0, last_right: 1.0, last_width: 1.0 }
    }
}

impl Processor for Pan {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (pan, width) = (v[0].clamp(-100.0, 100.0) / 100.0, v[1].clamp(0.0, 200.0) / 100.0);
        let swap = v[2] >= 0.5;
        let left_gain = if pan > 0.0 { 1.0 - pan } else { 1.0 };
        let right_gain = if pan < 0.0 { 1.0 + pan } else { 1.0 };
        if self.last_left < 0.0 {
            self.last_left = left_gain;
            self.last_right = right_gain;
            self.last_width = width;
        }
        let still = !swap && left_gain == 1.0 && right_gain == 1.0 && width == 1.0 && self.last_left == 1.0 && self.last_right == 1.0 && self.last_width == 1.0;
        if !still {
            let count = left.len();
            for i in 0..count {
                // Eased across the block from where the last one left them.
                let f = (i + 1) as f64 / count as f64;
                let spread = self.last_width + (width - self.last_width) * f;
                let (mid, apart) = ((left[i] + right[i]) * 0.5, (left[i] - right[i]) * 0.5 * spread);
                let (mut to_left, mut to_right) = (mid + apart, mid - apart);
                if swap {
                    std::mem::swap(&mut to_left, &mut to_right);
                }
                left[i] = to_left * (self.last_left + (left_gain - self.last_left) * f);
                right[i] = to_right * (self.last_right + (right_gain - self.last_right) * f);
            }
        }
        self.last_left = left_gain;
        self.last_right = right_gain;
        self.last_width = width;
    }

    fn tail(&self, _v: &[f64]) -> i64 {
        0
    }
}

#[derive(Default)]
struct Tremolo {
    phase: f64,
}

impl Processor for Tremolo {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (rate, depth) = (v[0].clamp(0.1, 20.0), v[1].clamp(0.0, 100.0) / 100.0);
        let (chop, stereo) = (v[2] >= 0.5, v[3] >= 0.5);
        let step = TURN * rate / RATE;
        for i in 0..left.len() {
            if depth > 0.0 {
                // Full at the start of each turn, lowest half way round.
                let mut wave = self.phase.cos();
                if chop {
                    wave = (6.0 * wave).tanh() / 6f64.tanh();
                }
                let up = 0.5 + 0.5 * wave;
                left[i] *= 1.0 - depth * (1.0 - up);
                right[i] *= if stereo { 1.0 - depth * up } else { 1.0 - depth * (1.0 - up) };
            }
            self.phase += step;
            if self.phase >= TURN {
                self.phase -= TURN;
            }
        }
    }

    fn tail(&self, _v: &[f64]) -> i64 {
        0
    }

    fn phase(&mut self) -> Option<&mut f64> {
        Some(&mut self.phase)
    }
}

#[derive(Default)]
struct LoFi {
    held: [f64; 2],
}

impl Processor for LoFi {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], from: i64) {
        let bits = (v[0].round() as i64).clamp(1, 16) as i32;
        let hold = (v[1].round() as i64).clamp(1, 64);
        let (drive, mix) = (v[2].clamp(0.0, 100.0) / 100.0, v[3].clamp(0.0, 100.0) / 100.0);
        let stair = f64::from(1i32 << (16 - bits)); // one step, in 16-bit sample units
        let push = 1.0 + 9.0 * drive;
        let pushed = push.tanh();
        for i in 0..left.len() {
            // Held from a sample counted from the layer's start, so it holds the
            // same wherever play begins.
            if (from + i as i64) % hold == 0 {
                self.held = [left[i], right[i]];
            }
            for side in 0..2 {
                let x = if side == 1 { &mut right[i] } else { &mut left[i] };
                let mut rough = self.held[side];
                if drive > 0.0 {
                    rough = (rough / 32768.0 * push).tanh() / pushed * 32768.0;
                }
                rough = (rough / stair).round() * stair;
                *x = if mix >= 1.0 { rough } else { *x * (1.0 - mix) + rough * mix };
            }
        }
    }

    fn tail(&self, _v: &[f64]) -> i64 {
        128
    }
}

// ---- Dynamics --------------------------------------------------------------------------------

/// How much a smoothed value keeps of itself each sample, to go most of the
/// way (63%) toward where it is headed in `milliseconds`.
fn kept_each_sample(milliseconds: f64) -> f64 {
    (-1000.0 / (milliseconds.max(0.01) * RATE)).exp()
}

/// A sample's size against full scale (32768), in dB.
fn level_in_db(magnitude: f64) -> f64 {
    20.0 * (magnitude / 32768.0).max(1e-9).log10()
}

/// Loud parts turned down: the louder side read, in dB, the turning down eased
/// in by Attack and out by Release, then Makeup.
#[derive(Default)]
struct Compressor {
    /// dB turned down now.
    down: f64,
}

impl Processor for Compressor {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (threshold, ratio) = (v[0].clamp(-60.0, 0.0), v[1].clamp(1.0, 20.0));
        let attack = kept_each_sample(v[2].clamp(0.1, 200.0));
        let release = kept_each_sample(v[3].clamp(5.0, 2000.0));
        let (makeup, share) = (v[4].clamp(0.0, 24.0), 1.0 - 1.0 / ratio);
        for i in 0..left.len() {
            let over = level_in_db(left[i].abs().max(right[i].abs())) - threshold;
            let goal = if over > 0.0 { over * share } else { 0.0 };
            self.down = quiet(goal + (self.down - goal) * if goal > self.down { attack } else { release });
            // Nothing turned down and no Makeup: the sound exactly as it was.
            if self.down == 0.0 && makeup == 0.0 {
                continue;
            }
            let gain = 10f64.powf((makeup - self.down) / 20.0);
            left[i] *= gain;
            right[i] *= gain;
        }
    }

    fn tail(&self, v: &[f64]) -> i64 {
        held_tail(v[3].clamp(5.0, 2000.0) * RATE / 1000.0 * 7.0)
    }
}

/// Never past the Ceiling: pushed, then a peak over the Ceiling turned down at
/// once, the turning down let go over Release.
struct Limiter {
    gain: f64,
}

impl Default for Limiter {
    fn default() -> Limiter {
        Limiter { gain: 1.0 }
    }
}

impl Processor for Limiter {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let ceiling = 10f64.powf(v[0].clamp(-24.0, 0.0) / 20.0) * 32768.0;
        let push = 10f64.powf(v[1].clamp(0.0, 24.0) / 20.0);
        let release = kept_each_sample(v[2].clamp(1.0, 1000.0));
        for i in 0..left.len() {
            let (pushed_left, pushed_right) = (left[i] * push, right[i] * push);
            let peak = pushed_left.abs().max(pushed_right.abs());
            let allowed = if peak > ceiling { ceiling / peak } else { 1.0 };
            self.gain = if allowed < self.gain { allowed } else { allowed + (self.gain - allowed) * release };
            // Not pushed and nothing over: the sound exactly as it was.
            if self.gain == 1.0 && push == 1.0 {
                continue;
            }
            left[i] = pushed_left * self.gain;
            right[i] = pushed_right * self.gain;
        }
    }

    fn tail(&self, v: &[f64]) -> i64 {
        held_tail(v[2].clamp(1.0, 1000.0) * RATE / 1000.0 * 7.0)
    }
}

/// Quiet parts turned off: open while the sound is over the Threshold and for
/// Hold after, eased open by Attack and closed by Release down to Closed At.
struct Gate {
    gain: f64,
    held: i64,
}

impl Default for Gate {
    fn default() -> Gate {
        Gate { gain: 1.0, held: 0 }
    }
}

impl Processor for Gate {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (threshold, closed_at) = (v[0].clamp(-100.0, 0.0), v[1].clamp(-100.0, 0.0));
        let closed_gain = if closed_at <= -100.0 { 0.0 } else { 10f64.powf(closed_at / 20.0) };
        let attack = kept_each_sample(v[2].clamp(0.05, 50.0));
        let release = kept_each_sample(v[4].clamp(5.0, 2000.0));
        let hold = (v[3].clamp(0.0, 2000.0) * RATE / 1000.0).round() as i64;
        for i in 0..left.len() {
            if level_in_db(left[i].abs().max(right[i].abs())) >= threshold {
                self.held = hold + 1;
            }
            let opened = self.held > 0;
            if self.held > 0 {
                self.held -= 1;
            }
            let goal = if opened { 1.0 } else { closed_gain };
            self.gain = quiet(goal + (self.gain - goal) * if goal > self.gain { attack } else { release });
            // Open (or closed at 0 dB): the sound exactly as it was.
            if self.gain == 1.0 {
                continue;
            }
            left[i] *= self.gain;
            right[i] *= self.gain;
        }
    }

    fn tail(&self, v: &[f64]) -> i64 {
        held_tail((v[3].clamp(0.0, 2000.0) + v[4].clamp(5.0, 2000.0) * 7.0) * RATE / 1000.0)
    }
}

/// Sharp S sounds turned down as they come: the highs above Above, heard from
/// both sides together through a steep cut, followed (fast up, slower down),
/// and wherever they are over the Threshold a high shelf turns the highs alone
/// down by as much, to Turn Down at most. Nothing over: the sound exactly as
/// it was. Hear What Goes plays what the shelf takes away instead.
#[derive(Default)]
struct DeEss {
    listen_low: Biquad,
    listen_high: Biquad,
    shelf: Biquad,
    heard: f64,
    down: f64,
}

impl Processor for DeEss {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (threshold, above) = (v[0].clamp(-60.0, 0.0), v[1].clamp(2000.0, 12000.0));
        let most = v[2].clamp(0.0, 24.0);
        let what_goes = v[3] >= 0.5;
        // A fourth-order cut below Above, as a Butterworth pairs two.
        self.listen_low.high_pass(above, 0.5412);
        self.listen_high.high_pass(above, 1.3066);
        let (rise, fall) = (kept_each_sample(0.5), kept_each_sample(60.0));
        let w = Biquad::omega(above);
        let (c, sine) = (w.cos(), w.sin());
        // Above may have moved: the shelf is worked out again.
        let mut shelf_down = -1.0;
        for i in 0..left.len() {
            let both = self.listen_low.run(0, (left[i] + right[i]) * 0.5);
            let high = self.listen_high.run(0, both).abs();
            self.heard = quiet(high + (self.heard - high) * if high > self.heard { rise } else { fall });
            let goal = (level_in_db(self.heard) - threshold).clamp(0.0, most);
            self.down = quiet(goal + (self.down - goal) * if goal > self.down { rise } else { fall });
            if goal == 0.0 && self.down < 1e-4 {
                self.down = 0.0;
            }
            if self.down != shelf_down {
                self.shelf.high_shelf_at(c, sine, -self.down);
                shelf_down = self.down;
            }
            let (soft_left, soft_right) = (self.shelf.run(0, left[i]), self.shelf.run(1, right[i]));
            if what_goes {
                left[i] = if self.down == 0.0 { 0.0 } else { left[i] - soft_left };
                right[i] = if self.down == 0.0 { 0.0 } else { right[i] - soft_right };
            } else if self.down > 0.0 {
                left[i] = soft_left;
                right[i] = soft_right;
            }
        }
    }

    /// Let go of within half a second.
    fn tail(&self, _v: &[f64]) -> i64 {
        24000
    }
}

const STAGES: usize = 6;

/// Six all-pass stages swept by a slow wave and fed back, mixed with the
/// sound: notches moving up and down it. The two sides sweep a quarter turn
/// apart.
#[derive(Default)]
struct Phaser {
    stage_in: [[f64; STAGES]; 2],
    stage_out: [[f64; STAGES]; 2],
    fed: [f64; 2],
    phase: f64,
}

impl Processor for Phaser {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (rate, depth) = (v[0].clamp(0.02, 10.0), v[1].clamp(0.0, 100.0) / 100.0);
        let (lowest, again) = (v[2].clamp(50.0, 2000.0), v[3].clamp(-95.0, 95.0) / 100.0);
        let mix = v[4].clamp(0.0, 100.0) / 100.0;
        let step = TURN * rate / RATE;
        for i in 0..left.len() {
            // Up to five octaves above Lowest at full Depth.
            let sway = [0.5 - 0.5 * self.phase.cos(), 0.5 - 0.5 * (self.phase + PI / 2.0).cos()];
            for side in 0..2 {
                let x = if side == 1 { &mut right[i] } else { &mut left[i] };
                let hertz = (lowest * 2f64.powf(5.0 * depth * sway[side])).min(RATE * 0.45);
                let t = (PI * hertz / RATE).tan();
                let a = (t - 1.0) / (t + 1.0);
                let mut y = *x + again * self.fed[side];
                for k in 0..STAGES {
                    let passed = quiet(a * y + self.stage_in[side][k] - a * self.stage_out[side][k]);
                    self.stage_in[side][k] = y;
                    self.stage_out[side][k] = passed;
                    y = passed;
                }
                self.fed[side] = y;
                if mix > 0.0 {
                    *x = *x * (1.0 - 0.5 * mix) + y * 0.5 * mix;
                }
            }
            self.phase += step;
            if self.phase >= TURN {
                self.phase -= TURN;
            }
        }
    }

    fn tail(&self, v: &[f64]) -> i64 {
        held_tail(2400.0 * (rounds_to_fade(v[3].clamp(-95.0, 95.0) / 100.0) + 1.0))
    }

    fn phase(&mut self) -> Option<&mut f64> {
        Some(&mut self.phase)
    }
}

// ---- Voice -----------------------------------------------------------------------------------

const WINDOW: i32 = 2048;
const REACH: i32 = 256;
const COMPARE: i32 = 512;
const PITCH_STORE: i32 = 4096;

/// Higher or lower without going faster or slower: the sound read back from a
/// short store by two reads moving through it at the new speed, half a window
/// apart, each faded in and out across its window. As a read starts its window
/// again it is moved (by up to REACH samples) to where what it reads lines up
/// with the other read, so the two never cancel as one fades into the other.
struct Pitch {
    store: [Vec<f64>; 2],
    was_read: Vec<f64>,
    could_read: Vec<f64>,
    head: i32,
    read_phase: [f64; 2],
    moved: [i32; 2],
}

impl Default for Pitch {
    fn default() -> Pitch {
        Pitch {
            store: [vec![0.0; PITCH_STORE as usize], vec![0.0; PITCH_STORE as usize]],
            was_read: vec![0.0; (COMPARE / 2) as usize],
            could_read: vec![0.0; (2 * REACH + COMPARE) as usize],
            head: 0,
            read_phase: [0.0, 0.5],
            moved: [0, 0],
        }
    }
}

impl Pitch {
    fn delay_of(&self, k: usize) -> f64 {
        1.0 + f64::from(REACH) + self.read_phase[k] * f64::from(WINDOW) + f64::from(self.moved[k])
    }

    /// Both sides together, `back` samples behind the write head.
    fn heard_at(&self, back: i32) -> f64 {
        let at = ((self.head - back) & (PITCH_STORE - 1)) as usize;
        self.store[0][at] + self.store[1][at]
    }

    /// Where restarting read `k` lines up best with the other: the past each
    /// would have read just now, compared every second sample.
    fn line_up(&mut self, k: usize) -> i32 {
        let other_back = self.delay_of(1 - k).round() as i32;
        for j in 0..COMPARE / 2 {
            self.was_read[j as usize] = self.heard_at(other_back + 2 * j);
        }
        // could_read[m] is what the read moved by m - REACH would start from.
        let nearest = (1.0 + f64::from(REACH) + self.read_phase[k] * f64::from(WINDOW)).round() as i32 - REACH;
        for m in 0..2 * REACH + COMPARE {
            self.could_read[m as usize] = self.heard_at(nearest + m);
        }
        let score = |m: i32| {
            let (mut together, mut energy) = (0.0, 0.0);
            for j in 0..COMPARE / 2 {
                let heard = self.could_read[(m + 2 * j) as usize];
                together += self.was_read[j as usize] * heard;
                energy += heard * heard;
            }
            together / f64::sqrt(energy + 1e-9)
        };
        let mut best = 0;
        let mut best_score = score(REACH);
        for m in 0..=2 * REACH {
            let s = score(m);
            if s > best_score {
                best_score = s;
                best = m - REACH;
            }
        }
        best
    }
}

impl Processor for Pitch {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let ratio = 2f64.powf(v[0].clamp(-24.0, 24.0) / 12.0);
        let mix = v[1].clamp(0.0, 100.0) / 100.0;
        let step = (1.0 - ratio) / f64::from(WINDOW);
        let mask = i64::from(PITCH_STORE - 1);
        for i in 0..left.len() {
            self.store[0][self.head as usize] = left[i];
            self.store[1][self.head as usize] = right[i];
            // At 0 semitones the reads stand still and the sound is left exactly
            // as it was.
            if ratio != 1.0 && mix > 0.0 {
                let mut shifted = [0.0f64; 2];
                for k in 0..2 {
                    let fade = (PI * self.read_phase[k]).sin();
                    let weight = fade * fade;
                    let back = f64::from(self.head) - self.delay_of(k);
                    let whole = back.floor();
                    let part = back - whole;
                    let older = (whole as i64 & mask) as usize;
                    let newer = ((whole as i64 + 1) & mask) as usize;
                    for side in 0..2 {
                        shifted[side] += weight * (self.store[side][older] * (1.0 - part) + self.store[side][newer] * part);
                    }
                }
                left[i] += (shifted[0] - left[i]) * mix;
                right[i] += (shifted[1] - right[i]) * mix;
            }
            for k in 0..2 {
                self.read_phase[k] += step;
                let restarted = self.read_phase[k] >= 1.0 || self.read_phase[k] < 0.0;
                if self.read_phase[k] >= 1.0 {
                    self.read_phase[k] -= 1.0;
                } else if self.read_phase[k] < 0.0 {
                    self.read_phase[k] += 1.0;
                }
                if restarted {
                    self.moved[k] = self.line_up(k);
                }
            }
            self.head = (self.head + 1) & (PITCH_STORE - 1);
        }
    }

    fn tail(&self, _v: &[f64]) -> i64 {
        i64::from(PITCH_STORE)
    }
}

const VIBRATO_STORE: usize = 2048;

/// The pitch wobbling around where it is: the sound read from a short store a
/// moment behind, the moment swaying between none and twice Reach.
struct Vibrato {
    store: [Vec<f64>; 2],
    head: usize,
    phase: f64,
}

impl Default for Vibrato {
    fn default() -> Vibrato {
        Vibrato { store: [vec![0.0; VIBRATO_STORE], vec![0.0; VIBRATO_STORE]], head: 0, phase: 0.0 }
    }
}

impl Processor for Vibrato {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (rate, cents) = (v[0].clamp(1.0, 15.0), v[1].clamp(0.0, 100.0));
        // Read at a speed swaying by up to 2^(cents/1200) either way.
        let reach = (2f64.powf(cents / 1200.0) - 1.0) / (TURN * rate) * RATE;
        let step = TURN * rate / RATE;
        let mask = VIBRATO_STORE as i64 - 1;
        for i in 0..left.len() {
            self.store[0][self.head] = left[i];
            self.store[1][self.head] = right[i];
            if reach > 0.0 {
                let back = self.head as f64 - reach * (1.0 - self.phase.cos());
                let whole = back.floor();
                let part = back - whole;
                let older = (whole as i64 & mask) as usize;
                let newer = ((whole as i64 + 1) & mask) as usize;
                left[i] = self.store[0][older] * (1.0 - part) + self.store[0][newer] * part;
                right[i] = self.store[1][older] * (1.0 - part) + self.store[1][newer] * part;
            }
            self.phase += step;
            if self.phase >= TURN {
                self.phase -= TURN;
            }
            self.head = (self.head + 1) & (VIBRATO_STORE - 1);
        }
    }

    fn tail(&self, _v: &[f64]) -> i64 {
        VIBRATO_STORE as i64
    }

    fn phase(&mut self) -> Option<&mut f64> {
        Some(&mut self.phase)
    }
}

/// The sound times a steady tone (a ring modulator): a robot voice.
#[derive(Default)]
struct Robot {
    phase: f64,
}

impl Processor for Robot {
    fn run(&mut self, v: &[f64], left: &mut [f64], right: &mut [f64], _from: i64) {
        let (hertz, mix) = (v[0].clamp(10.0, 2000.0), v[1].clamp(0.0, 100.0) / 100.0);
        let step = TURN * hertz / RATE;
        for i in 0..left.len() {
            if mix > 0.0 {
                let times = 1.0 - mix + mix * self.phase.cos();
                left[i] *= times;
                right[i] *= times;
            }
            self.phase += step;
            if self.phase >= TURN {
                self.phase -= TURN;
            }
        }
    }

    fn tail(&self, _v: &[f64]) -> i64 {
        0
    }

    fn phase(&mut self) -> Option<&mut f64> {
        Some(&mut self.phase)
    }
}

fn processor(kind: &str) -> Option<Box<dyn Processor>> {
    Some(match kind {
        "cut" => Box::<Cut>::default(),
        "hum" => Box::<Hum>::default(),
        "eq" => Box::<Eq>::default(),
        "echo" => Box::<Echo>::default(),
        "room" => Box::<Room>::default(),
        "chorus" => Box::<Chorus>::default(),
        "pan" => Box::<Pan>::default(),
        "tremolo" => Box::<Tremolo>::default(),
        "lofi" => Box::<LoFi>::default(),
        "compressor" => Box::<Compressor>::default(),
        "limiter" => Box::<Limiter>::default(),
        "gate" => Box::<Gate>::default(),
        "deess" => Box::<DeEss>::default(),
        "phaser" => Box::<Phaser>::default(),
        "pitch" => Box::<Pitch>::default(),
        "vibrato" => Box::<Vibrato>::default(),
        "robot" => Box::<Robot>::default(),
        _ => return None,
    })
}

// ---- Running them ----------------------------------------------------------------------------

struct Stage {
    about: &'static SoundEffectKind,
    uid: String,
    processor: Option<Box<dyn Processor>>,
    /// Each parameter's curve on the layer.
    curves: Vec<Option<usize>>,
    /// Each parameter's value kept with the effect.
    stored: Vec<f64>,
}

impl Stage {
    /// Parameter `k` at a layer frame.
    fn value(&self, l: &Layer, k: usize, layer_frame: f64) -> f64 {
        match self.curves[k] {
            Some(curve) => keyed_value(l, curve, &self.about.parameters[k], layer_frame),
            None => self.stored[k],
        }
    }

    fn values(&self, l: &Layer, layer_frame: f64, into: &mut Vec<f64>) {
        into.clear();
        into.extend((0..self.about.parameters.len()).map(|k| self.value(l, k, layer_frame)));
    }
}

/// A layer's own sound over any stretch of its span, added into a buffer of
/// zeros: `(first, count, into)`.
pub type Dry<'a> = dyn FnMut(i64, i64, &mut [i64]) + 'a;

struct State {
    next: i64,
    layer_id: Wtf8,
    /// The kinds and uids that are on, in order.
    shape: String,
    backwards: bool,
    stages: Vec<Stage>,
}

impl State {
    /// The sound through the stages over `count` samples from composition
    /// sample `start`, added into `out` -- or, with no `out`, only heard by the
    /// effects (to fill them with what came before).
    #[allow(clippy::too_many_arguments)]
    fn stretch(&mut self, l: &Layer, fps: i32, start: i64, count: i64, dry: &mut Dry, mut out: Option<&mut [i64]>) {
        const PIECE: i64 = 4096;
        let (span_start, span_stop) = span(l, fps);
        let mut raw = Vec::new();
        let (mut left, mut right, mut values) = (Vec::new(), Vec::new(), Vec::new());
        let mut done = 0;
        while done < count {
            let piece = PIECE.min(count - done);
            let piece_start = start + done;
            raw.clear();
            raw.resize(piece as usize * 2, 0i64);
            if self.backwards {
                // The same stretch mirrored within the span, read forwards and
                // turned round.
                dry(span_start + span_stop - (piece_start + piece), piece, &mut raw);
                let n = piece as usize;
                for k in 0..n / 2 {
                    raw.swap(k * 2, (n - 1 - k) * 2);
                    raw.swap(k * 2 + 1, (n - 1 - k) * 2 + 1);
                }
            } else {
                dry(piece_start, piece, &mut raw);
            }
            left.clear();
            right.clear();
            for pair in raw.chunks_exact(2) {
                left.push(pair[0] as f64);
                right.push(pair[1] as f64);
            }
            for b in (0..piece as usize).step_by(BLOCK) {
                let length = BLOCK.min(piece as usize - b);
                let sample = piece_start + b as i64;
                let layer_frame = sample as f64 * f64::from(fps) / RATE - l.start;
                for stage in &mut self.stages {
                    stage.values(l, layer_frame, &mut values);
                    if let Some(processor) = &mut stage.processor {
                        processor.run(&values, &mut left[b..b + length], &mut right[b..b + length], sample - span_start);
                    }
                }
            }
            if let Some(out) = out.as_deref_mut() {
                for k in 0..piece as usize {
                    let heard = |v: f64| if v.is_finite() { v.clamp(-1e9, 1e9) } else { 0.0 };
                    out[(done as usize + k) * 2] += heard(left[k]).round() as i64;
                    out[(done as usize + k) * 2 + 1] += heard(right[k]).round() as i64;
                }
            }
            done += PIECE;
        }
    }
}

/// Where a swaying stage is in its sway at composition sample `at`: its Rate
/// gone round from the layer's start (step by step when Rate is keyed).
fn sway_at(l: &Layer, stage: &Stage, fps: i32, span_start: i64, at: i64) -> f64 {
    let since = (at - span_start).max(0);
    let keyed = stage.curves.first().copied().flatten().filter(|&c| l.at(c).is_some_and(|p| p.keys.len() > 1));
    let mut turned = 0.0;
    if keyed.is_none() {
        turned = TURN * stage.value(l, 0, 0.0) * since as f64 / RATE;
    } else {
        const STEP: i64 = 480; // a hundredth of a second
        let mut s = 0;
        while s < since {
            let layer_frame = (span_start + s) as f64 * f64::from(fps) / RATE - l.start;
            turned += TURN * stage.value(l, 0, layer_frame) * STEP.min(since - s) as f64 / RATE;
            s += STEP;
        }
    }
    turned % TURN
}

/// The layer's sound through its effects. One run per layer per listener: a
/// read that carries on from the last one carries the effects on with it; any
/// other starts them afresh, fed first with up to `prime_limit` samples of
/// what came just before, so that an echo already sounding is heard.
#[derive(Default)]
pub struct SoundEffectsRun {
    state: Option<Box<State>>,
}

impl SoundEffectsRun {
    /// Forget what is ringing: the next read starts afresh.
    pub fn restart(&mut self) {
        self.state = None;
    }

    /// `count` stereo samples from composition sample `first` (48 kHz), added
    /// into `sum` -- within the layer's own span, which is where its effects
    /// ring too.
    #[allow(clippy::too_many_arguments)]
    pub fn add(&mut self, l: &Layer, fps: i32, first: i64, count: i64, dry: &mut Dry, sum: &mut [i64], prime_limit: i64) {
        if count <= 0 {
            return;
        }
        let fps = fps.max(1);
        let (span_start, span_stop) = span(l, fps);
        let (from, until) = (first.max(span_start), (first + count).min(span_stop));
        if from >= until {
            return;
        }
        // What is on, in order; Play Backwards turns the sound round before any
        // of them.
        let mut shape = String::new();
        let mut backwards = false;
        let mut active: Vec<(&Object, &'static SoundEffectKind)> = Vec::new();
        for effect in effects(l).iter().filter_map(Json::as_object) {
            if is_off(effect) {
                continue;
            }
            let Some(about) = kind(&text_of(effect, "kind")) else { continue };
            shape += &format!("{}:{};", about.id, text_of(effect, "uid"));
            if about.id == "backwards" {
                backwards = true;
            } else {
                active.push((effect, about));
            }
        }
        let run = self.state.get_or_insert_with(|| Box::new(State { next: i64::MIN, layer_id: Wtf8::new(), shape: String::new(), backwards: false, stages: Vec::new() }));
        let out = &mut sum[(from - first) as usize * 2..(until - first) as usize * 2];
        if active.is_empty() && !backwards {
            dry(from, until - from, out);
            run.next = until;
            return;
        }
        let fresh = run.next != from || run.shape != shape || run.layer_id != l.id || run.backwards != backwards;
        if run.shape != shape || run.layer_id != l.id {
            run.stages = active.iter().map(|&(effect, about)| Stage { about, uid: text_of(effect, "uid"), processor: None, curves: Vec::new(), stored: Vec::new() }).collect();
        }
        run.shape = shape;
        run.layer_id = l.id.clone();
        run.backwards = backwards;
        // The values as the layer has them now: a slider moved while playing is
        // heard.
        for (stage, &(effect, about)) in run.stages.iter_mut().zip(&active) {
            stage.curves = about.parameters.iter().map(|p| l.find_extra(&curve_id(&stage.uid, p.id))).collect();
            stage.stored = about.parameters.iter().map(|p| stored_value(effect, p)).collect();
        }
        if fresh {
            // Afresh: each effect empty, then fed what came before for as long as
            // it rings.
            let mut ring = 0i64;
            let mut values = Vec::new();
            let layer_frame = from as f64 * f64::from(fps) / RATE - l.start;
            for stage in &mut run.stages {
                stage.processor = processor(stage.about.id);
                stage.values(l, layer_frame, &mut values);
                ring += stage.processor.as_ref().map_or(0, |p| p.tail(&values));
            }
            run.stages.retain(|s| s.processor.is_some());
            let prime_from = span_start.max(from - prime_limit.max(0).min(ring));
            for stage in &mut run.stages {
                if stage.processor.as_mut().is_some_and(|p| p.phase().is_some()) {
                    let at = sway_at(l, stage, fps, span_start, prime_from);
                    if let Some(phase) = stage.processor.as_mut().and_then(|p| p.phase()) {
                        *phase = at;
                    }
                }
            }
            if prime_from < from {
                run.stretch(l, fps, prime_from, from - prime_from, dry, None);
            }
        }
        run.stretch(l, fps, from, until - from, dry, Some(out));
        run.next = until;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(effects: &[Object]) -> Layer {
        let mut l = Layer::new();
        l.kind = "audio".into();
        l.start = 0.0;
        l.duration = 60.0;
        l.extra.insert("soundEffects", Json::Array(effects.iter().cloned().map(Json::Object).collect()));
        l
    }

    fn with(kind_id: &str, values: &[(&str, f64)]) -> Object {
        let mut e = new_effect(&Layer::new(), kind_id).unwrap();
        for &(k, v) in values {
            e.insert(k, Json::Double(v));
        }
        e
    }

    /// A tone on the left, a lower one on the right.
    fn music(frames: usize) -> Vec<i16> {
        (0..frames)
            .flat_map(|n| {
                let t = n as f64 / RATE;
                [(8000.0 * (TURN * 440.0 * t).sin()) as i16, (6000.0 * (TURN * 110.0 * t).sin()) as i16]
            })
            .collect()
    }

    fn through(l: &Layer, pcm: &[i16], first: i64, count: i64, pieces: i64) -> Vec<i64> {
        let mut run = SoundEffectsRun::default();
        let mut out = Vec::new();
        let mut at = first;
        while at < first + count {
            let take = pieces.min(first + count - at);
            let mut sum = vec![0i64; take as usize * 2];
            let mut dry = |a: i64, n: i64, into: &mut [i64]| add_straight_sound(pcm, l, 30, a, n, into);
            run.add(l, 30, at, take, &mut dry, &mut sum, 48000 * 8);
            out.extend(sum);
            at += take;
        }
        out
    }

    #[test]
    fn a_setting_that_does_nothing_leaves_the_sound_as_it_was() {
        let pcm = music(96000);
        let dry: Vec<i64> = pcm[..24000 * 2].iter().map(|&v| i64::from(v)).collect();
        for effect in [
            with("cut", &[]),
            with("hum", &[("depth", 0.0)]),
            with("eq", &[]),
            with("compressor", &[("ratio", 1.0)]),
            with("echo", &[("level", 0.0)]),
            with("room", &[("mix", 0.0)]),
            with("chorus", &[("mix", 0.0)]),
            with("pan", &[]),
            with("tremolo", &[("depth", 0.0)]),
            with("lofi", &[("mix", 0.0)]),
            with("phaser", &[("mix", 0.0)]),
            with("pitch", &[("pitch", 0.0)]),
            with("vibrato", &[("depth", 0.0)]),
            with("robot", &[("mix", 0.0)]),
            with("limiter", &[("ceiling", 0.0)]),
            with("gate", &[("closedAt", 0.0)]),
            with("deess", &[("most", 0.0)]),
        ] {
            let name = text_of(&effect, "kind");
            assert_eq!(through(&layer(&[effect]), &pcm, 0, 24000, 24000), dry, "{name}");
        }
    }

    #[test]
    fn pieces_and_one_read_give_the_same_samples() {
        let pcm = music(96000);
        for kind_id in ["cut", "echo", "room", "chorus", "tremolo", "lofi", "compressor", "phaser", "pitch", "vibrato", "robot", "deess", "gate", "hum", "limiter"] {
            let mut effect = with(kind_id, &[]);
            if kind_id == "cut" {
                effect.insert("highCut", Json::Double(900.0));
            }
            let l = layer(&[effect]);
            // Pieces that are multiples of the 64-sample block, as every block
            // then starts where it did.
            assert_eq!(through(&l, &pcm, 0, 19200, 19200), through(&l, &pcm, 0, 19200, 1600), "{kind_id}");
        }
    }

    #[test]
    fn an_echo_is_heard_after_its_time_and_from_a_later_start() {
        let mut pcm = vec![0i16; 96000 * 2];
        pcm[0] = 10000;
        pcm[1] = 10000;
        let l = layer(&[with("echo", &[("time", 100.0), ("feedback", 0.0), ("level", 50.0), ("darken", 0.0)])]);
        let all = through(&l, &pcm, 0, 24000, 24000);
        assert_eq!((all[0], all[4800 * 2]), (10000, 5000));
        // Begun just before the echo, it is still there: the run is fed what
        // came before.
        let later = through(&l, &pcm, 4736, 128, 128);
        assert_eq!(later[64 * 2], 5000);
    }

    #[test]
    fn played_backwards_the_end_comes_first() {
        let pcm: Vec<i16> = (0..96000).flat_map(|n| [(n % 30000) as i16, 0]).collect();
        let l = layer(&[with("backwards", &[])]);
        // 60 frames at 30 fps: samples 0..96000.
        let out = through(&l, &pcm, 0, 4, 4);
        assert_eq!(out[0], i64::from(pcm[95999 * 2]));
        assert_eq!(out[6], i64::from(pcm[95996 * 2]));
    }

    #[test]
    fn keys_win_over_the_stored_value_and_names_count_twins() {
        let mut l = layer(&[with("echo", &[])]);
        let p = kind("echo").unwrap().parameter("time").unwrap();
        let first = effects(&l)[0].as_object().unwrap().clone();
        assert_eq!(effect_value(&l, &first, p, 0.0), 350.0);
        let curve = l.add_extra(&curve_id("1", "time"), 500.0);
        assert_eq!(effect_value(&l, &first, p, 0.0), 500.0);
        l.at_mut(curve).unwrap().keys.edit(|list| wavy_core::keys::set(list, 0.0, 700.0));
        assert_eq!(effect_value(&l, &first, p, 10.0), 700.0);
        assert_eq!(curve_name(&l, "Sound/1/time").as_deref(), Some("Echo Time"));
        let second = new_effect(&l, "echo").unwrap();
        assert_eq!(text_of(&second, "uid"), "2");
        let mut list = effects(&l).to_vec();
        list.push(Json::Object(second));
        l.extra.insert("soundEffects", Json::Array(list));
        assert_eq!(curve_name(&l, "Sound/2/time").as_deref(), Some("Echo 2 Time"));
        assert_eq!(curve_name(&l, "Sound/9/time"), None);
        assert!(has_sound_effects(&l));
    }
}
