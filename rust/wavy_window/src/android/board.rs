//! What was copied, in this program or another (ClipboardManager). The system says on the
//! screen when a program looks: it is looked into only for a paste. A picture passes
//! between programs here as an address of somebody's, which is not done: only texts go.

use std::sync::Mutex;

use super::java::{self, l, Java, Object};

/// Kept inside where the program is only tried (`--unheard` and its like leave the
/// person's own alone).
static KEPT: Mutex<Option<String>> = Mutex::new(None);

fn tried() -> bool {
    std::env::var_os("WAVY_FLO_HOME").is_some()
}

fn board(java: Java) -> Option<Object> {
    java.get(super::activity(), c"getSystemService", c"(Ljava/lang/String;)Ljava/lang/Object;", &[l(java.text("clipboard"))])
}

/// Which of the texts copied so far is there: another number, another text.
pub fn serial() -> u32 {
    if tried() {
        return KEPT.lock().map_or(0, |k| k.as_ref().map_or(0, |t| t.len() as u32 + 1));
    }
    // (When it was put there, as the system notes it, without looking at what it is.)
    super::ask::on_the_systems_thread(|java| {
        let about = java.get(board(java)?, c"getPrimaryClipDescription", c"()Landroid/content/ClipDescription;", &[])?;
        Some(java.call(about, c"getTimestamp", c"()J", &[])?.long() as u32)
    })
    .unwrap_or(0)
}

pub fn text() -> Option<String> {
    if tried() {
        return KEPT.lock().ok()?.clone();
    }
    super::ask::on_the_systems_thread(|java| {
        let clip = java.get(board(java)?, c"getPrimaryClip", c"()Landroid/content/ClipData;", &[])?;
        if java.call(clip, c"getItemCount", c"()I", &[])?.int() < 1 {
            return None;
        }
        let item = java.get(clip, c"getItemAt", c"(I)Landroid/content/ClipData$Item;", &[java::i(0)])?;
        let text = java.get(item, c"coerceToText", c"(Landroid/content/Context;)Ljava/lang/CharSequence;", &[l(super::activity())])?;
        Some(java.said(text))
    })
    .filter(|t| !t.is_empty())
}

pub fn picture() -> Option<Vec<u8>> {
    None
}

pub fn set_text(text: &str) {
    if tried() {
        if let Ok(mut kept) = KEPT.lock() {
            *kept = Some(text.to_owned());
        }
        return;
    }
    let text = text.to_owned();
    super::ask::on_the_systems_thread(move |java| {
        let (name, text) = (java.text("Wavy-Flo"), java.text(&text));
        let clip = java.call_static(c"android/content/ClipData", c"newPlainText", c"(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;", &[l(name), l(text)])?.object();
        java.call(board(java)?, c"setPrimaryClip", c"(Landroid/content/ClipData;)V", &[l(clip)]).map(|_| ())
    });
}

pub fn set_picture(_: &[u8]) {}
