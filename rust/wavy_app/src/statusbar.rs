//! The status bar: how frames are made and kept (the drawing device, where
//! the frames ahead are kept, how much of them, exact or light, Clear), what
//! the cache wrote, the machine's load and the last frame's cost. A message
//! takes the controls' place for a while, as Qt's status bar shows one.

use std::time::{Duration, Instant};

use eframe::egui::{self, Align, CornerRadius, Layout, RichText, Stroke, Vec2};
use wavy_script::{settings, V};

use crate::app::State;
use crate::prerender::{self, BUDGETS};
use crate::theme;

/// What the bar remembers between moments.
pub struct Bar {
    said: Option<String>,
    since: Option<Instant>,
    /// The processor's own time and the clock at the last reading, and the
    /// share it came to.
    read: Option<(u64, Instant)>,
    cpu: Option<f64>,
    ram: u64,
    /// The graphics card's load, sampled by a thread of its own.
    gpu: Option<gpu::Load>,
}

impl Default for Bar {
    fn default() -> Bar {
        Bar { said: None, since: None, read: None, cpu: None, ram: 0, gpu: None }
    }
}

impl Bar {
    fn read_load(&mut self) {
        let now = Instant::now();
        if self.read.is_some_and(|(_, at)| now.duration_since(at) < Duration::from_millis(1000)) {
            return;
        }
        let spent = process_time();
        if let Some((was, at)) = self.read {
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            let wall = now.duration_since(at).as_secs_f64().max(0.001);
            self.cpu = Some((spent.saturating_sub(was) as f64 / 1.0e7 / wall / cores * 100.0).clamp(0.0, 100.0));
        }
        self.read = Some((spent, now));
        self.ram = working_set();
    }
}

pub fn show(ui: &mut egui::Ui, s: &mut State) {
    // What the cache wrote, counted whether the controls show or not.
    let (tally, reached) = s.prerender.disk_writes();
    if reached {
        s.status = format!("Today's disk write limit ({} GB) is reached: the cache keeps frames in memory until tomorrow.", tally.limit);
    }
    let message = {
        let bar = &mut s.statusbar;
        match &bar.said {
            Some(said) if *said == s.status => {}
            Some(_) => {
                bar.said = Some(s.status.clone());
                bar.since = Some(Instant::now());
            }
            // What was said while opening is not shown over the controls.
            None => bar.said = Some(s.status.clone()),
        }
        let left = bar.since.and_then(|at| Duration::from_secs(5).checked_sub(at.elapsed()));
        if let Some(left) = left {
            ui.ctx().request_repaint_after(left);
        }
        left.map(|_| s.status.clone()).filter(|m| !m.is_empty())
    };
    s.statusbar.read_load();
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if theme::classic() {
            ui.spacing_mut().interact_size.y = 18.0;
            ui.spacing_mut().button_padding.y = 1.0;
        }
        match message {
            Some(message) => {
                ui.label(RichText::new(message).size(11.0).color(theme::TEXT()));
            }
            None => controls(ui, s),
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let grip = ui.allocate_exact_size(Vec2::new(8.0, 12.0), egui::Sense::hover()).0;
            for k in 0..3 {
                let d = k as f32 * 3.5;
                ui.painter().line_segment([egui::pos2(grip.right() - 8.0 + d, grip.bottom()), egui::pos2(grip.right(), grip.bottom() - 8.0 + d)], Stroke::new(1.0, theme::hex(0x6E6E78)));
            }
            let small = |t: String| RichText::new(t).size(11.0).color(theme::two(0xD0D0D8, 0xA2A2A2));
            let frame = s.frame_ms.map_or("\u{2014}".to_string(), |ms| if ms >= 1000.0 { format!("{:.2} s", ms / 1000.0) } else { format!("{ms:.1} ms") });
            let mut device = if s.frame_on_card { "CPU + GPU effects" } else { "CPU" }.to_string();
            if s.live.from_worker {
                device += " async";
            }
            // Playing and stepped down to keep up: said, as the Qt program does.
            let level = s.live.adaptive.level;
            let adaptive = if let Some(rate) = s.pace.rate().filter(|_| s.playing.is_some()) {
                // As After Effects says it.
                format!(" \u{B7} playing {rate:.1} of {} fps, not real time yet", s.scene.fps)
            } else if s.playing.is_some() && level > 0 {
                let samples = crate::previewwork::BLUR[level];
                let blur = if samples > 1 { format!("{samples} samples") } else { "off".to_string() };
                format!(" \u{B7} adaptive {}%, motion blur {blur}", (s.live.adaptive.scale() * 100.0).round())
            } else if s.live.drag.level > 0 {
                format!(" \u{B7} adaptive {}% while dragging", (crate::previewwork::DRAG[s.live.drag.level].0 * 100.0).round())
            } else {
                String::new()
            };
            ui.label(small(format!("Frame: {frame} \u{B7} {device} \u{B7} UI {:.1} ms{adaptive}", s.ui_ms))).on_hover_text("Frame: wall-clock time for the latest rendered frame, including GPU readback and effects. UI: time the last panel sync spent updating controls and the timeline, excluding repaints. Both are cost per edit, not measured playback FPS.");
            let gigabyte = 1024.0 * 1024.0 * 1024.0;
            let ram = s.statusbar.ram as f64;
            let of = wavy_render::machine::memory().max(1) as f64;
            let cpu = s.statusbar.cpu.map_or("N/A".to_string(), |c| format!("{c:.1}%"));
            let graphics = s.statusbar.gpu.get_or_insert_with(gpu::Load::start).get().map_or("N/A".to_string(), |g| format!("{g:.1}%"));
            let engine = if cfg!(target_os = "macos") { "share of the time the card worked for this process" } else { "busiest available process engine counter (including render/copy/decode)" };
            ui.label(small(format!("CPU {cpu}   RAM {:.2} GB ({:.1}%)   GPU {graphics}", ram / gigabyte, ram / of * 100.0))).on_hover_text(format!("Wavy-Flo process usage. CPU: share of total logical CPU capacity. RAM: resident working set and percentage of physical RAM. GPU: {engine}; not total GPU or VRAM. N/A: counter unavailable. Sampled approximately once per second in a background worker."));
        });
    });
}

/// A combo of the bar's, small.
fn combo(ui: &mut egui::Ui, id: &str, width: f32, shown: &str, body: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    egui::ComboBox::from_id_salt(id).width(width).selected_text(RichText::new(shown).size(11.0)).show_ui(ui, body).response
}

fn controls(ui: &mut egui::Ui, s: &mut State) {
    compositing(ui, s);
    where_kept(ui, s);
    size(ui, s);
    quality(ui, s);
    let clear = if theme::classic() {
        ui.add(egui::Button::new(RichText::new("Clear").size(11.0)).min_size(Vec2::new(46.0, 18.0)))
    } else {
        ui.add(egui::Button::new(RichText::new("Clear").size(11.0).color(theme::hex(0xA0A0A0))).fill(theme::hex(0x242424)).stroke(Stroke::new(1.0, theme::hex(0x333333))).corner_radius(CornerRadius::same(3)).min_size(Vec2::new(54.0, 22.0)))
    };
    if clear.on_hover_text("Clear Cache: empty the frames rendered ahead (memory and disk) and the pictures kept between frames. The preview renders them again as it needs them. (Edit > Cache and Performance > Clear Cache)").clicked() {
        crate::filetools::clear_cache(s);
    }
    disk_writes(ui, s);
    usage(ui, s);
}

/// CPU rendering, or the card taking the shader effects too.
fn compositing(ui: &mut egui::Ui, s: &mut State) {
    let card = wavy_render::card::standing();
    if card.is_none() {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    let usable = !matches!(card, Some(Err(_)));
    let on = usable && wavy_render::card::enabled();
    let workers = wavy_render::machine::cores();
    let tip = if usable {
        format!("CPU rendering: layers and pixel effects on up to {workers} CPU workers, the same picture on any machine. CPU + GPU: the card takes the pixel effects and whatever else it can, the CPU the rest, and anything the card cannot do falls back to it. Applies to preview and export.")
    } else {
        let why = card.as_ref().and_then(|card| card.as_ref().err()).map_or("", String::as_str);
        format!("No usable GPU was found ({why}), so rendering runs on up to {workers} CPU workers.")
    };
    let mut chosen = None;
    combo(ui, "compositing", 140.0, if on { "CPU + GPU rendering" } else { "CPU rendering" }, |ui| {
        if ui.selectable_label(!on, "CPU rendering").clicked() {
            chosen = Some(false);
        }
        if ui.add_enabled(usable, egui::Button::selectable(on, "CPU + GPU rendering")).clicked() {
            chosen = Some(true);
        }
    })
    .on_hover_text(tip);
    if let Some(v) = chosen.filter(|&v| v != on) {
        crate::filetools::set_use_gpu(s, v);
    }
}

/// In memory, on disk, or the disk's folder chosen.
fn where_kept(ui: &mut egui::Ui, s: &mut State) {
    let disk = s.prerender.on_disk();
    let base = prerender::cache_base();
    let drive = wavy_script::places::drive(&base);
    let on_disk = if drive.is_empty() { "On disk".to_string() } else { format!("On disk ({drive})") };
    let mut chosen = None;
    let mut pick = false;
    combo(ui, "cache where", 108.0, if disk { &on_disk } else { "In memory" }, |ui| {
        if ui.selectable_label(!disk, "In memory").clicked() {
            chosen = Some(false);
        }
        let room = prerender::free_space(&base).map(|free| format!("\n{:.1} GB free on {drive}{}", free as f64 / 1_073_741_824.0, if cfg!(windows) { "\\" } else { "" })).unwrap_or_default();
        if ui.selectable_label(disk, &on_disk).on_hover_text(format!("{}{room}", base.display())).clicked() {
            chosen = Some(true);
        }
        if ui.selectable_label(false, "Choose folder\u{2026}").clicked() {
            pick = true;
        }
    })
    .on_hover_text("Where pre-rendered frames are kept. On disk holds much more than memory (best on an SSD); Choose folder\u{2026}, or Edit > Cache and Performance > Cache Folder, picks which drive.");
    if pick && crate::filetools::pick_cache_folder() {
        chosen = Some(true);
    } else if chosen == Some(disk) {
        chosen = None;
    }
    if let Some(on_disk) = chosen {
        settings::app_set("render", "cacheOnDisk", &V::from(on_disk));
        if let Some(why) = s.prerender.apply_location(on_disk, true) {
            s.status = why;
        }
    }
}

/// How much is kept: "Cache off" and the sizes, those the place cannot hold
/// greyed out.
fn size(ui: &mut egui::Ui, s: &mut State) {
    let budget = if prerender::wanted() { s.prerender.budget() as u64 } else { 0 };
    let shown = BUDGETS.iter().find(|b| b.1 << 20 == budget).map_or_else(|| format!("Cache {} MB", budget >> 20), |b| b.0.to_string());
    let mut chosen = None;
    let r = combo(ui, "cache budget", 100.0, &shown, |ui| {
        let ceiling = s.prerender.ceiling();
        for (name, mb) in BUDGETS {
            let fits = mb == 0 || (mb << 20) <= ceiling;
            if ui.add_enabled(fits, egui::Button::selectable(shown == name, name)).clicked() {
                chosen = Some(mb << 20);
            }
        }
    });
    r.on_hover_ui(|ui| {
        ui.label(note(s));
    });
    if let Some(bytes) = chosen {
        s.prerender.set_budget(bytes as usize);
    }
}

/// Exact frames, or light ones.
fn quality(ui: &mut egui::Ui, s: &mut State) {
    let light = s.prerender.light();
    let mut chosen = None;
    combo(ui, "cache quality", 92.0, if light { "Light frames" } else { "Exact frames" }, |ui| {
        if ui.selectable_label(!light, "Exact frames").clicked() {
            chosen = Some(false);
        }
        if ui.selectable_label(light, "Light frames").clicked() {
            chosen = Some(true);
        }
    })
    .on_hover_text("Exact frames: the cache keeps every pixel as it was rendered. Light frames: busy frames are kept compressed with a little loss -- several times less memory and disk, and less writing to the drive. Flat frames stay exact. Only the preview uses the cache; renders and exports are always drawn in full.");
    if let Some(v) = chosen.filter(|&v| v != light) {
        s.prerender.set_light(v);
    }
}

/// What was written to the drive today, and the daily limit.
fn disk_writes(ui: &mut egui::Ui, s: &mut State) {
    let (tally, _) = s.prerender.disk_writes();
    let gigabyte = 1_073_741_824.0;
    let day = tally.today as f64 / gigabyte;
    let mut label = if day < 10.0 { format!("Disk {day:.1} GB") } else { format!("Disk {day:.0} GB") };
    if tally.limit > 0 {
        label += &format!(" / {}", tally.limit);
    }
    let allowed = if tally.limit > 0 { format!(" of {} GB allowed{}", tally.limit, if tally.reached() { " (reached)" } else { "" }) } else { ", no limit".to_string() };
    let tip = format!(
        "What the cache has written to the drive.\nToday: {day:.2} GB{allowed}\nThis session: {:.2} GB\nSince counting began: {:.1} GB\n\nOnly frames that do not fit in memory are written, never while playing. Past the daily limit the cache keeps frames in memory instead; they look the same. Click to change the limit. \"In memory\" writes nothing at all.",
        tally.session as f64 / gigabyte,
        tally.total as f64 / gigabyte
    );
    let mut chosen = None;
    ui.scope(|ui| {
        ui.visuals_mut().button_frame = false;
        ui.menu_button(RichText::new(label).size(11.0).color(theme::hex(0xA0A6BA)), |ui| {
            ui.label(RichText::new("Daily disk write limit").size(11.0).weak());
            for gb in [0i64, 5, 20, 50, 100] {
                let name = if gb == 0 { "No limit".to_string() } else { format!("{gb} GB a day") };
                if ui.selectable_label(tally.limit == gb, name).clicked() {
                    chosen = Some(gb);
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text(tip);
    });
    if let Some(gb) = chosen {
        s.prerender.set_write_limit(gb);
    }
}

/// How much is kept now, beside the controls.
fn usage(ui: &mut egui::Ui, s: &mut State) {
    let (frames, bytes) = s.prerender.told();
    let fps = s.scene.fps.max(1);
    let activity = s.prerender.caching().map(|a| format!(" \u{B7} {a}")).unwrap_or_default();
    let text = if frames > 0 {
        format!("\u{B7} {:.1} s \u{B7} {:.0} MB{activity}", frames as f64 / f64::from(fps), bytes as f64 / 1_048_576.0)
    } else {
        activity.trim().to_string()
    };
    if text.is_empty() {
        return;
    }
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(11.0).color(theme::hex(0x77778D))).on_hover_ui(|ui| {
        ui.label(note(s));
    });
}

/// What the cache does, how far it reaches, and where.
fn note(s: &State) -> String {
    let mut note = String::from(
        "Frames render ahead on low-priority background workers while preview plays. The current frame keeps most CPU cores; the green strip under the ruler is what is ready. Editing one layer only drops the frames that layer is on screen for, so the rest of the timeline stays ready. It caches half a minute ahead of the playhead; on disk, the first part stays in memory and only the rest is written.",
    );
    let fps = f64::from(s.scene.fps.max(0));
    let (frames, bytes) = s.prerender.told();
    if !prerender::wanted() {
        note += " Off, nothing is kept: playing draws the next few seconds ahead and lets go of each frame once it is shown.";
    } else if s.prerender.budget() > 0 && fps > 0.0 {
        let [w, h] = s.prerender.target().unwrap_or([1, 1]).map(|v| v.max(1));
        let per_frame = if frames > 0 { bytes as f64 / frames as f64 } else { (w * h * 4) as f64 };
        note += &format!(" At {w}x{h} this holds about {:.0} s of timeline.", s.prerender.budget() as f64 / per_frame / fps);
    }
    let physical = wavy_render::machine::memory();
    if physical > 0 {
        note += &format!(" Held in RAM, not on disk: this machine has {:.1} GB, and sizes it could not hold are greyed out.", physical as f64 / 1_073_741_824.0);
    }
    note
}

/// The graphics card's load for this program (performance_monitor.cpp).
mod gpu {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    /// The last reading, as the bits of a number; NaN until there is one.
    pub struct Load(Arc<AtomicU64>);

    impl Load {
        pub fn start() -> Load {
            let value = Arc::new(AtomicU64::new(f64::NAN.to_bits()));
            #[cfg(any(windows, target_os = "macos"))]
            {
                let shared = Arc::downgrade(&value);
                let _ = std::thread::Builder::new().name("gpu load".into()).spawn(move || sample(shared));
            }
            Load(value)
        }

        pub fn get(&self) -> Option<f64> {
            Some(f64::from_bits(self.0.load(Ordering::Relaxed))).filter(|v| v.is_finite())
        }
    }

    /// The busiest of this process's GPU engines, once a second.
    #[cfg(windows)]
    fn sample(value: std::sync::Weak<AtomicU64>) {
        use windows::core::w;
        use windows::Win32::System::Performance::{
            PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
        };
        // SAFETY: a query and its counter, closed below; the buffer is as large as
        // asked and aligned for its items.
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return;
            }
            let mut counter = PDH_HCOUNTER::default();
            if PdhAddEnglishCounterW(query, w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut counter) != 0 {
                let _ = PdhCloseQuery(query);
                return;
            }
            let mine = format!("pid_{}_", std::process::id());
            let mut primed = false;
            while let Some(value) = value.upgrade() {
                let mut reading = f64::NAN;
                if PdhCollectQueryData(query) == 0 {
                    if primed {
                        let (mut bytes, mut count) = (0u32, 0u32);
                        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None) == PDH_MORE_DATA && bytes < 32 << 20 {
                            let mut storage = vec![0u64; (bytes as usize).div_ceil(8)];
                            let items = storage.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                            if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, Some(items)) == 0 {
                                for item in std::slice::from_raw_parts(items, count as usize) {
                                    let status = item.FmtValue.CStatus;
                                    if (status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA) && item.szName.to_string().is_ok_and(|n| n.starts_with(&mine)) {
                                        let busy = item.FmtValue.Anonymous.doubleValue;
                                        reading = if reading.is_nan() { busy } else { reading.max(busy) };
                                    }
                                }
                            }
                        }
                    }
                    primed = true;
                }
                value.store(if reading.is_nan() { reading } else { reading.clamp(0.0, 100.0) }.to_bits(), Ordering::Relaxed);
                drop(value);
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            let _ = PdhCloseQuery(query);
        }
    }

    /// How much of the time the card worked for this process, once a second.
    #[cfg(target_os = "macos")]
    fn sample(value: std::sync::Weak<AtomicU64>) {
        let mut last = None;
        while let Some(value) = value.upgrade() {
            let now = worked().map(|t| (t, std::time::Instant::now()));
            let share = now.zip(last).map(|((t, at), (before, then)): ((u64, std::time::Instant), (u64, std::time::Instant))| {
                t.saturating_sub(before) as f64 / at.duration_since(then).as_nanos().max(1) as f64 * 100.0
            });
            value.store(share.map_or(f64::NAN, |s| s.clamp(0.0, 100.0)).to_bits(), Ordering::Relaxed);
            last = now;
            drop(value);
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }

    /// For how long the card has worked for this process, in billionths of a
    /// second: what a Mac's own card notes down beside each program that has
    /// it open. None where a card notes nothing.
    #[cfg(target_os = "macos")]
    pub(super) fn worked() -> Option<u64> {
        use std::ffi::{c_char, c_void};

        use objc2::rc::{autoreleasepool, Retained};
        use objc2::runtime::AnyObject;
        use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

        #[link(name = "IOKit", kind = "framework")]
        extern "C" {
            fn IOServiceMatching(name: *const c_char) -> *mut c_void;
            fn IOServiceGetMatchingServices(port: u32, matching: *mut c_void, found: *mut u32) -> i32;
            fn IOIteratorNext(iterator: u32) -> u32;
            fn IORegistryEntryGetChildIterator(entry: u32, plane: *const c_char, found: *mut u32) -> i32;
            fn IORegistryEntryCreateCFProperty(entry: u32, key: *const c_void, allocator: *const c_void, options: u32) -> *mut c_void;
            fn IOObjectRelease(object: u32) -> i32;
        }

        /// Something the system told of, or a list of such, given back when it is
        /// let go.
        struct Entry(u32);
        impl Entry {
            /// The next of a list.
            fn next(&self) -> Option<Entry> {
                // SAFETY: a list, held.
                Some(unsafe { IOIteratorNext(self.0) }).filter(|&e| e != 0).map(Entry)
            }

            /// What it says of itself under a name.
            fn said(&self, name: &str) -> Option<Retained<AnyObject>> {
                let name = NSString::from_str(name);
                // SAFETY: a string is one to Core Foundation too; what comes is ours
                // to let go.
                unsafe { Retained::from_raw(IORegistryEntryCreateCFProperty(self.0, Retained::as_ptr(&name).cast(), std::ptr::null(), 0).cast()) }
            }
        }
        impl Drop for Entry {
            fn drop(&mut self) {
                // SAFETY: held until now.
                unsafe { IOObjectRelease(self.0) };
            }
        }
        /// Those of a list, one after another.
        fn each(list: Entry) -> impl Iterator<Item = Entry> {
            std::iter::from_fn(move || list.next())
        }

        autoreleasepool(|_| {
            let mine = format!("pid {},", std::process::id());
            let mut found = 0;
            // SAFETY: a name that lives on, and a place for the list; the matching
            // is used up by the call.
            let cards = unsafe { (IOServiceGetMatchingServices(0, IOServiceMatching(c"IOAccelerator".as_ptr()), &mut found) == 0).then_some(Entry(found)) }?;
            let users = each(cards).filter_map(|card| {
                let mut found = 0;
                // SAFETY: as above.
                unsafe { (IORegistryEntryGetChildIterator(card.0, c"IOService".as_ptr(), &mut found) == 0).then_some(Entry(found)) }
            });
            let ours = users.flat_map(each).filter(|user| user.said("IOUserClientCreator").and_then(|c| c.downcast::<NSString>().ok()).is_some_and(|c| c.to_string().starts_with(&mine)));
            let mut all = None;
            for usage in ours.filter_map(|user| user.said("AppUsage")?.downcast::<NSArray>().ok()) {
                // (Nothing in it yet before the first work is given.)
                all = all.or(Some(0));
                for one in usage.iter() {
                    let time = one.downcast_ref::<NSDictionary>().and_then(|d| d.objectForKey(&NSString::from_str("accumulatedGPUTime")));
                    all = all.zip(time.and_then(|t| t.downcast::<NSNumber>().ok())).map(|(all, t)| all + t.unsignedLongLongValue()).or(all);
                }
            }
            all
        })
    }
}

#[cfg(windows)]
mod os {
    #[repr(C)]
    #[derive(Default)]
    pub struct FileTime {
        pub low: u32,
        pub high: u32,
    }

    #[repr(C)]
    pub struct Counters {
        pub cb: u32,
        pub faults: u32,
        pub sizes: [usize; 8],
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcess() -> isize;
        pub fn GetProcessTimes(process: isize, created: *mut FileTime, exited: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
        pub fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, size: u32) -> i32;
    }
}

/// The processor time this program has had, in tenths of a microsecond.
pub(crate) fn process_time() -> u64 {
    process_times().iter().sum()
}

/// The same apart: its own, and what the system took for it (memory put in
/// place, threads woken, files).
#[cfg(windows)]
pub(crate) fn process_times() -> [u64; 2] {
    let (mut a, mut b, mut kernel, mut user) = (os::FileTime::default(), os::FileTime::default(), os::FileTime::default(), os::FileTime::default());
    // SAFETY: the process's own handle and four places for its times.
    if unsafe { os::GetProcessTimes(os::GetCurrentProcess(), &mut a, &mut b, &mut kernel, &mut user) } == 0 {
        return [0; 2];
    }
    [user, kernel].map(|t| (u64::from(t.high) << 32) | u64::from(t.low))
}

/// How many pages of memory have been put in place for this program.
#[cfg(windows)]
pub(crate) fn pages_placed() -> u64 {
    let mut c = os::Counters { cb: std::mem::size_of::<os::Counters>() as u32, faults: 0, sizes: [0; 8] };
    // SAFETY: counters of the size said.
    let told = unsafe { os::K32GetProcessMemoryInfo(os::GetCurrentProcess(), &mut c, c.cb) } != 0;
    if told { u64::from(c.faults) } else { 0 }
}

/// The memory this program holds now (its working set).
#[cfg(windows)]
fn working_set() -> u64 {
    let mut c = os::Counters { cb: std::mem::size_of::<os::Counters>() as u32, faults: 0, sizes: [0; 8] };
    // SAFETY: counters of the size said.
    if unsafe { os::K32GetProcessMemoryInfo(os::GetCurrentProcess(), &mut c, c.cb) } == 0 {
        return 0;
    }
    c.sizes[1] as u64
}

/// What the system tells of a process (libproc's proc_taskinfo).
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Default)]
struct TaskInfo {
    virtual_size: u64,
    resident_size: u64,
    /// In the clock's own ticks.
    user: u64,
    system: u64,
    threads_user: u64,
    threads_system: u64,
    counts: [i32; 12],
}

#[cfg(target_os = "macos")]
fn task_info() -> Option<TaskInfo> {
    extern "C" {
        fn proc_pidinfo(process: i32, kind: i32, argument: u64, into: *mut TaskInfo, size: i32) -> i32;
    }
    const TASK_INFO: i32 = 4;
    let mut told = TaskInfo::default();
    let size = std::mem::size_of::<TaskInfo>() as i32;
    // SAFETY: a place of the size said.
    let written = unsafe { proc_pidinfo(std::process::id() as i32, TASK_INFO, 0, &mut told, size) };
    (written == size).then_some(told)
}

#[cfg(target_os = "macos")]
pub(crate) fn pages_placed() -> u64 {
    // (pti_faults.)
    task_info().map_or(0, |t| t.counts[1] as u32 as u64)
}

#[cfg(target_os = "macos")]
pub(crate) fn process_times() -> [u64; 2] {
    #[repr(C)]
    #[derive(Default)]
    struct Timebase {
        nanoseconds: u32,
        ticks: u32,
    }
    extern "C" {
        fn mach_timebase_info(into: *mut Timebase) -> i32;
    }
    let mut base = Timebase::default();
    // SAFETY: a place for what is told.
    if unsafe { mach_timebase_info(&mut base) } != 0 || base.ticks == 0 {
        return [0; 2];
    }
    task_info().map_or([0; 2], |t| [t.user, t.system].map(|t| (u128::from(t) * u128::from(base.nanoseconds) / u128::from(base.ticks) / 100) as u64))
}

#[cfg(target_os = "macos")]
fn working_set() -> u64 {
    task_info().map_or(0, |t| t.resident_size)
}

/// An iPad and Android tell a program these of itself alone.
#[cfg(any(target_os = "ios", target_os = "android"))]
mod itself {
    /// `struct timeval` and `struct rusage`. (Android's millionths are twice as wide, their
    /// lower half first: never more than a million.)
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Time {
        seconds: i64,
        millionths: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Used {
        user: Time,
        system: Time,
        sizes: [i64; 4],
        /// Pages put in place without the drive, and with it.
        faults: [i64; 2],
        rest: [i64; 8],
    }

    fn used() -> Used {
        extern "C" {
            fn getrusage(who: i32, into: *mut Used) -> i32;
        }
        let mut used = Used::default();
        // SAFETY: this program's own (0), into a place as large as said.
        unsafe { getrusage(0, &mut used) };
        used
    }

    pub fn times() -> [u64; 2] {
        let used = used();
        [used.user, used.system].map(|t| t.seconds as u64 * 10_000_000 + t.millionths as u64 * 10)
    }

    pub fn faults() -> u64 {
        used().faults.iter().sum::<i64>() as u64
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn process_times() -> [u64; 2] {
    itself::times()
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn pages_placed() -> u64 {
    itself::faults()
}

/// (What an iPad and Android end a program for having too much of.)
#[cfg(any(target_os = "ios", target_os = "android"))]
fn working_set() -> u64 {
    wavy_gpu::computer::ours()
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
pub(crate) fn process_times() -> [u64; 2] {
    [0; 2]
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
pub(crate) fn pages_placed() -> u64 {
    0
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
fn working_set() -> u64 {
    0
}

#[cfg(test)]
mod tests {
    /// Work given to the card is told of, once it is done.
    #[test]
    #[cfg(target_os = "macos")]
    fn the_cards_work_for_this_program() {
        let Some(card) = wavy_gpu::card() else { return };
        let Some(before) = super::gpu::worked() else {
            eprintln!("{} tells nothing", card.description());
            return;
        };
        let shader = "#version 330 core\nuniform sampler2D src;out vec4 result;\nvoid main(){vec4 c=texelFetch(src,ivec2(gl_FragCoord.xy),0);for(int i=0;i<200;i++)c=sin(c*1.01+0.1);result=c;}\n";
        let uniforms = wavy_gpu::Uniforms { depth: 32, scale: 1.0, ..Default::default() };
        card.run(shader, &vec![0.5; 1024 * 1024 * 4], 1024, 1024, &uniforms, 1).expect("drawn");
        let more = |_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            super::gpu::worked().filter(|now| *now > before)
        };
        let now = (0..100).find_map(more).expect("its time counted");
        eprintln!("{:.2} ms of the card's", (now - before) as f64 / 1e6);
        assert!(now - before < 5_000_000_000, "{}", now - before);
    }
}
