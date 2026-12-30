//! The effect packs as parts of the program, each named as its file beside the
//! desktop's is, and in the order those files are read. (Of the SDK's samples the
//! one that films are made with; the others show the older plugins' ways, which
//! are a library's.)

use wavy_render::packs::BuiltIn;

pub static PACKS: [BuiltIn; 12] = [
    BuiltIn { name: "Wavy-Color.wfx", effects: wavy_color::effects },
    BuiltIn { name: "Wavy-Key.wfx", effects: wavy_key::effects },
    BuiltIn { name: "Wavy-Lens.wfx", effects: wavy_lens::effects },
    BuiltIn { name: "Wavy-Motion.wfx", effects: wavy_motion::effects },
    BuiltIn { name: "Wavy-Noise.wfx", effects: wavy_noise::effects },
    BuiltIn { name: "Wavy-Pop.wfx", effects: wavy_pop::effects },
    BuiltIn { name: "Wavy-Stylize.wfx", effects: wavy_stylize::effects },
    BuiltIn { name: "Wavy-Sway.wfx", effects: wavy_sway::effects },
    BuiltIn { name: "Wavy-Transition.wfx", effects: wavy_transition::effects },
    BuiltIn { name: "Wavy-VFX.wfx", effects: wavy_vfx::effects },
    BuiltIn { name: "Wavy-Wayang.wfx", effects: wavy_wayang::effects },
    BuiltIn { name: "WavyGlassWobble.wfx", effects: wavy_sample_glass_wobble::effects },
];
