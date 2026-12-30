//! A property's expression (`Property::expression` in engine.h): its text, and
//! the program read from it when it reads as one -- one record the core owns,
//! counted, and shared between copies of the property as its keys are
//! (keys.rs). With it a property is the core's through and through: its base,
//! its keys, its expression, the switch for it and its place in the layer
//! (PROJECT-STATE.md, stage 2).
//!
//! A record never changes once made: setting an expression makes a new one.
//! So sharing it needs no copy on write, and a reference into a step of the
//! history can never write into it.

use std::sync::atomic::{fence, AtomicUsize, Ordering};

use crate::{read_expression, WavyExpression};

/// The record. The first four members are what C++ reads in place
/// (`WavyPropertyExpression` in wavy_core.h); the rest is the core's own.
#[repr(C)]
pub struct PropertyExpression {
    refs: AtomicUsize,
    /// The program read from the text, or null when the text does not read as
    /// one -- the text is kept even so, to be put right.
    program: *const WavyExpression,
    text: *const u16,
    length: usize,
    owned_text: Box<[u16]>,
    read: Box<WavyExpression>,
}

impl PropertyExpression {
    /// The record for `text`, read: a program when it reads as one with at
    /// least one statement, as `compileExpression` took it.
    pub fn make(text: &[u16]) -> *mut PropertyExpression {
        let owned_text: Box<[u16]> = text.into();
        let read = Box::new(read_expression(&owned_text));
        let reads = read.error.is_empty() && !read.program.statements.is_empty();
        let program: *const WavyExpression = if reads { &*read } else { std::ptr::null() };
        let record = Box::new(PropertyExpression {
            refs: AtomicUsize::new(1),
            program,
            text: owned_text.as_ptr(),
            length: owned_text.len(),
            owned_text,
            read,
        });
        Box::into_raw(record)
    }

    /// Why the text does not read as a program (empty when it does, or when it
    /// says nothing).
    pub fn error(&self) -> &[u16] {
        &self.read.error
    }

    pub fn text(&self) -> &[u16] {
        &self.owned_text
    }

    pub fn reads(&self) -> bool {
        !self.program.is_null()
    }

    /// The program read, when the text reads as one.
    pub fn read_program(&self) -> Option<&WavyExpression> {
        // SAFETY: null, or the record's own `read`, which lives as long as it.
        unsafe { self.program.as_ref() }
    }
}

/// A property as both sides lay it out (engine.h's `Property`, `WavyProperty`
/// in wavy_core.h): what a layer's properties are made of when they move into
/// the core whole.
#[repr(C)]
pub struct Property {
    pub base: f64,
    pub keys: *mut crate::keys::Block,
    pub expression: *mut PropertyExpression,
    pub expression_on: bool,
    pub slot: i32,
}

const _: () = {
    assert!(std::mem::size_of::<Property>() == 32);
    assert!(std::mem::offset_of!(Property, keys) == 8);
    assert!(std::mem::offset_of!(Property, expression) == 16);
    assert!(std::mem::offset_of!(Property, expression_on) == 24);
    assert!(std::mem::offset_of!(Property, slot) == 28);
    assert!(std::mem::offset_of!(PropertyExpression, length) == 24);
};

/// One more property holds `e`.
///
/// # Safety
/// `e` is a live record.
pub unsafe fn retain(e: *mut PropertyExpression) {
    (*e).refs.fetch_add(1, Ordering::Relaxed);
}

/// A property lets `e` go; the last to do so frees it.
///
/// # Safety
/// `e` is a live record the caller held.
pub unsafe fn release(e: *mut PropertyExpression) {
    if (*e).refs.fetch_sub(1, Ordering::Release) == 1 {
        fence(Ordering::Acquire);
        drop(Box::from_raw(e));
    }
}

pub mod ffi {
    use super::*;

    /// The record for `length` UTF-16 units of text at `text`, read.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_property_expression_make(text: *const u16, length: usize) -> *mut PropertyExpression {
        PropertyExpression::make(if text.is_null() || length == 0 { &[] } else { std::slice::from_raw_parts(text, length) })
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_property_expression_retain(e: *mut PropertyExpression) {
        if !e.is_null() {
            retain(e);
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_property_expression_release(e: *mut PropertyExpression) {
        if !e.is_null() {
            release(e);
        }
    }

    /// Why the text does not read as a program: UTF-16, `*length` of it.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_property_expression_error(e: *const PropertyExpression, length: *mut usize) -> *const u16 {
        let error: &[u16] = match e.as_ref() {
            Some(e) => e.error(),
            None => &[],
        };
        if !length.is_null() {
            length.write(error.len());
        }
        error.as_ptr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn reads_keeps_and_is_counted() {
        let made = PropertyExpression::make(&utf16("value + time * 30"));
        unsafe {
            assert!((*made).reads());
            assert_eq!((*made).text(), &utf16("value + time * 30")[..]);
            assert_eq!(std::slice::from_raw_parts((*made).text, (*made).length), &utf16("value + time * 30")[..]);
            retain(made);
            release(made);
            release(made);
        }
        let broken = PropertyExpression::make(&utf16("1 +"));
        unsafe {
            assert!(!(*broken).reads());
            assert!(!(*broken).error().is_empty());
            assert_eq!((*broken).text(), &utf16("1 +")[..]);
            release(broken);
        }
    }
}
