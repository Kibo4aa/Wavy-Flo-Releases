//! Property sets: what every OpenFX object is described by (ofx_host.cpp's
//! PropertySet, and the property suite plug-ins read and write them with).
//! Plug-ins read and write them by name, from any of their threads.
//!
//! A set's address is its handle, so a set lives where it was made for as
//! long as the plug-in may hold it. A string read from a set stays where it
//! is until that property is written again.

use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::Mutex;

use crate::ffi::*;
use crate::lock;

/// The values of one property: all of one kind.
#[derive(Clone, Debug)]
pub(crate) enum Values {
    Int(Vec<c_int>),
    Double(Vec<f64>),
    String(Vec<CString>),
    Pointer(Vec<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Int,
    Double,
    String,
    Pointer,
}

impl Values {
    fn empty(kind: Kind) -> Values {
        match kind {
            Kind::Int => Values::Int(Vec::new()),
            Kind::Double => Values::Double(Vec::new()),
            Kind::String => Values::String(Vec::new()),
            Kind::Pointer => Values::Pointer(Vec::new()),
        }
    }
    fn kind(&self) -> Kind {
        match self {
            Values::Int(_) => Kind::Int,
            Values::Double(_) => Kind::Double,
            Values::String(_) => Kind::String,
            Values::Pointer(_) => Kind::Pointer,
        }
    }
    fn len(&self) -> usize {
        match self {
            Values::Int(v) => v.len(),
            Values::Double(v) => v.len(),
            Values::String(v) => v.len(),
            Values::Pointer(v) => v.len(),
        }
    }
    fn clear(&mut self) {
        match self {
            Values::Int(v) => v.clear(),
            Values::Double(v) => v.clear(),
            Values::String(v) => v.clear(),
            Values::Pointer(v) => v.clear(),
        }
    }
}

/// Text as C keeps it: up to its first NUL, if it has one.
pub(crate) fn c_text(text: &str) -> CString {
    let bytes = text.as_bytes();
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    CString::new(&bytes[..end]).unwrap_or_default()
}

/// A C string a plug-in handed over, as text (none for a null pointer).
///
/// # Safety
/// `text` is null or a NUL-terminated string.
pub(crate) unsafe fn text_of(text: *const c_char) -> Option<String> {
    if text.is_null() {
        None
    } else {
        Some(CStr::from_ptr(text).to_string_lossy().into_owned())
    }
}

fn put<T: Clone + Default>(v: &mut Vec<T>, index: usize, value: T) {
    if index >= v.len() {
        v.resize(index + 1, T::default());
    }
    v[index] = value;
}

#[derive(Default)]
pub(crate) struct PropertySet {
    values: Mutex<HashMap<Box<[u8]>, Values>>,
}

impl PropertySet {
    pub(crate) fn new() -> PropertySet {
        PropertySet::default()
    }

    /// Its handle: its own address.
    pub(crate) fn handle(&self) -> OfxPropertySetHandle {
        self as *const PropertySet as OfxPropertySetHandle
    }

    /// The set a handle names.
    ///
    /// # Safety
    /// `h` is null or the handle of a set that is still there.
    pub(crate) unsafe fn from_handle<'a>(h: OfxPropertySetHandle) -> Option<&'a PropertySet> {
        (h as *const PropertySet).as_ref()
    }

    /// Another set with the same properties.
    pub(crate) fn copy(&self) -> PropertySet {
        PropertySet { values: Mutex::new(lock(&self.values).clone()) }
    }

    /// The properties of `other` in place of these.
    pub(crate) fn assign(&self, other: &PropertySet) {
        if std::ptr::eq(self, other) {
            return;
        }
        let taken = lock(&other.values).clone();
        *lock(&self.values) = taken;
    }

    fn define(&self, name: &str, values: Values) {
        lock(&self.values).insert(name.as_bytes().into(), values);
    }
    pub(crate) fn set_int(&self, name: &str, v: &[i32]) {
        self.define(name, Values::Int(v.to_vec()));
    }
    pub(crate) fn set_double(&self, name: &str, v: &[f64]) {
        self.define(name, Values::Double(v.to_vec()));
    }
    pub(crate) fn set_string(&self, name: &str, v: &[&str]) {
        self.define(name, Values::String(v.iter().map(|s| c_text(s)).collect()));
    }
    pub(crate) fn set_pointer(&self, name: &str, v: *const c_void) {
        self.define(name, Values::Pointer(vec![v as usize]));
    }
    /// The property there with no values, ready to take `kind`.
    pub(crate) fn empty(&self, name: &str, kind: Kind) {
        self.define(name, Values::empty(kind));
    }

    pub(crate) fn get_int(&self, name: &str, index: usize, fallback: i32) -> i32 {
        match lock(&self.values).get(name.as_bytes()) {
            Some(Values::Int(v)) => v.get(index).copied().unwrap_or(fallback),
            Some(Values::Double(v)) => v.get(index).map(|&d| d as i32).unwrap_or(fallback),
            _ => fallback,
        }
    }
    pub(crate) fn get_double(&self, name: &str, index: usize, fallback: f64) -> f64 {
        match lock(&self.values).get(name.as_bytes()) {
            Some(Values::Double(v)) => v.get(index).copied().unwrap_or(fallback),
            Some(Values::Int(v)) => v.get(index).map(|&i| f64::from(i)).unwrap_or(fallback),
            _ => fallback,
        }
    }
    pub(crate) fn get_string(&self, name: &str, index: usize, fallback: &str) -> String {
        match lock(&self.values).get(name.as_bytes()) {
            Some(Values::String(v)) => {
                v.get(index).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| fallback.to_string())
            }
            _ => fallback.to_string(),
        }
    }
    pub(crate) fn strings(&self, name: &str) -> Vec<String> {
        match lock(&self.values).get(name.as_bytes()) {
            Some(Values::String(v)) => v.iter().map(|s| s.to_string_lossy().into_owned()).collect(),
            _ => Vec::new(),
        }
    }
    #[cfg(test)]
    pub(crate) fn dimension(&self, name: &str) -> usize {
        lock(&self.values).get(name.as_bytes()).map_or(0, Values::len)
    }
}

// --- What plug-ins asked for that this host does not have ------------------------
// A suite, or a property of the host or of the objects it hands them, for
// working out why one would not load (ofxHostGaps).
static GAPS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(crate) fn note_gap(what: String) {
    let mut gaps = lock(&GAPS);
    if gaps.len() < 512 {
        gaps.insert(what);
    }
}

pub(crate) fn host_gaps() -> Vec<String> {
    lock(&GAPS).iter().cloned().collect()
}

// --- The property suite ------------------------------------------------------------

/// The property `name` ready to take a value of `kind`: made if it is not
/// there, and an empty one takes the kind it is given. Whole numbers and
/// fractions go into each other; anything else is the wrong kind of value
/// (writable).
fn writable<'m>(map: &'m mut HashMap<Box<[u8]>, Values>, name: &[u8], kind: Kind) -> Option<&'m mut Values> {
    if !map.contains_key(name) {
        map.insert(name.into(), Values::empty(kind));
    }
    let v = map.get_mut(name)?;
    if v.len() == 0 && v.kind() != kind {
        *v = Values::empty(kind);
    }
    let numbers = matches!(v.kind(), Kind::Int | Kind::Double) && matches!(kind, Kind::Int | Kind::Double);
    if v.kind() == kind || numbers {
        Some(v)
    } else {
        None
    }
}

/// One value given by a plug-in, in the kind it gave it.
#[derive(Clone, Copy)]
enum One {
    Int(c_int),
    Double(f64),
    String(*const c_char),
    Pointer(*mut c_void),
}

impl One {
    fn kind(self) -> Kind {
        match self {
            One::Int(_) => Kind::Int,
            One::Double(_) => Kind::Double,
            One::String(_) => Kind::String,
            One::Pointer(_) => Kind::Pointer,
        }
    }
}

/// `value` into `v` at `index`, turned into the property's own kind where
/// that is a number.
unsafe fn store(v: &mut Values, index: usize, value: One) {
    match (v, value) {
        (Values::Int(v), One::Int(i)) => put(v, index, i),
        (Values::Int(v), One::Double(d)) => put(v, index, d as c_int),
        (Values::Double(v), One::Double(d)) => put(v, index, d),
        (Values::Double(v), One::Int(i)) => put(v, index, f64::from(i)),
        (Values::String(v), One::String(s)) => {
            let text = if s.is_null() { CString::default() } else { CStr::from_ptr(s).to_owned() };
            put(v, index, text)
        }
        (Values::Pointer(v), One::Pointer(p)) => put(v, index, p as usize),
        _ => {}
    }
}

unsafe fn set_one(h: OfxPropertySetHandle, name: *const c_char, index: c_int, value: One) -> OfxStatus {
    let Some(set) = PropertySet::from_handle(h) else { return kOfxStatErrBadHandle };
    if name.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let mut map = lock(&set.values);
    let Some(v) = writable(&mut map, CStr::from_ptr(name).to_bytes(), value.kind()) else { return kOfxStatErrValue };
    store(v, index as usize, value);
    kOfxStatOK
}

/// Setting n values makes the property exactly n long.
unsafe fn set_many(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    kind: Kind,
    nth: impl Fn(usize) -> One,
    given: bool,
) -> OfxStatus {
    let Some(set) = PropertySet::from_handle(h) else { return kOfxStatErrBadHandle };
    if name.is_null() || count < 0 || (count > 0 && !given) {
        return kOfxStatErrBadHandle;
    }
    let mut map = lock(&set.values);
    let Some(v) = writable(&mut map, CStr::from_ptr(name).to_bytes(), kind) else { return kOfxStatErrValue };
    v.clear();
    for k in 0..count as usize {
        store(v, k, nth(k));
    }
    kOfxStatOK
}

pub(crate) unsafe extern "C" fn prop_set_pointer(
    h: OfxPropertySetHandle,
    name: *const c_char,
    index: c_int,
    value: *mut c_void,
) -> OfxStatus {
    set_one(h, name, index, One::Pointer(value))
}
pub(crate) unsafe extern "C" fn prop_set_string(
    h: OfxPropertySetHandle,
    name: *const c_char,
    index: c_int,
    value: *const c_char,
) -> OfxStatus {
    set_one(h, name, index, One::String(value))
}
pub(crate) unsafe extern "C" fn prop_set_double(h: OfxPropertySetHandle, name: *const c_char, index: c_int, value: f64) -> OfxStatus {
    set_one(h, name, index, One::Double(value))
}
pub(crate) unsafe extern "C" fn prop_set_int(h: OfxPropertySetHandle, name: *const c_char, index: c_int, value: c_int) -> OfxStatus {
    set_one(h, name, index, One::Int(value))
}
pub(crate) unsafe extern "C" fn prop_set_pointer_n(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    values: *const *mut c_void,
) -> OfxStatus {
    set_many(h, name, count, Kind::Pointer, |k| One::Pointer(*values.add(k)), !values.is_null())
}
pub(crate) unsafe extern "C" fn prop_set_string_n(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    values: *const *const c_char,
) -> OfxStatus {
    set_many(h, name, count, Kind::String, |k| One::String(*values.add(k)), !values.is_null())
}
pub(crate) unsafe extern "C" fn prop_set_double_n(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    values: *const f64,
) -> OfxStatus {
    set_many(h, name, count, Kind::Double, |k| One::Double(*values.add(k)), !values.is_null())
}
pub(crate) unsafe extern "C" fn prop_set_int_n(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    values: *const c_int,
) -> OfxStatus {
    set_many(h, name, count, Kind::Int, |k| One::Int(*values.add(k)), !values.is_null())
}

/// The property a plug-in asks for, read with `read`; an unknown one is
/// noted as something this host lacks (readable).
unsafe fn get_one(
    h: OfxPropertySetHandle,
    name: *const c_char,
    index: c_int,
    read: impl FnOnce(&Values, usize) -> OfxStatus,
) -> OfxStatus {
    let Some(set) = PropertySet::from_handle(h) else { return kOfxStatErrBadHandle };
    if name.is_null() || index < 0 {
        return kOfxStatErrBadHandle;
    }
    let key = CStr::from_ptr(name).to_bytes();
    let map = lock(&set.values);
    let Some(v) = map.get(key) else {
        let owner = match map.get(kOfxPropType.as_bytes()) {
            Some(Values::String(s)) if !s.is_empty() => s[0].to_string_lossy().into_owned(),
            _ => "arguments".to_string(),
        };
        drop(map);
        note_gap(format!("property {} (on {owner})", String::from_utf8_lossy(key)));
        return kOfxStatErrUnknown;
    };
    let index = index as usize;
    if index >= v.len() {
        return kOfxStatErrBadIndex;
    }
    read(v, index)
}

pub(crate) unsafe extern "C" fn prop_get_pointer(
    h: OfxPropertySetHandle,
    name: *const c_char,
    index: c_int,
    value: *mut *mut c_void,
) -> OfxStatus {
    if value.is_null() {
        return kOfxStatErrBadHandle;
    }
    get_one(h, name, index, |v, k| match v {
        Values::Pointer(p) => {
            *value = p[k] as *mut c_void;
            kOfxStatOK
        }
        _ => kOfxStatErrValue,
    })
}
pub(crate) unsafe extern "C" fn prop_get_string(
    h: OfxPropertySetHandle,
    name: *const c_char,
    index: c_int,
    value: *mut *mut c_char,
) -> OfxStatus {
    if value.is_null() {
        return kOfxStatErrBadHandle;
    }
    get_one(h, name, index, |v, k| match v {
        Values::String(s) => {
            *value = s[k].as_ptr() as *mut c_char;
            kOfxStatOK
        }
        _ => kOfxStatErrValue,
    })
}
pub(crate) unsafe extern "C" fn prop_get_double(
    h: OfxPropertySetHandle,
    name: *const c_char,
    index: c_int,
    value: *mut f64,
) -> OfxStatus {
    if value.is_null() {
        return kOfxStatErrBadHandle;
    }
    get_one(h, name, index, |v, k| match v {
        Values::Double(d) => {
            *value = d[k];
            kOfxStatOK
        }
        Values::Int(i) => {
            *value = f64::from(i[k]);
            kOfxStatOK
        }
        _ => kOfxStatErrValue,
    })
}
pub(crate) unsafe extern "C" fn prop_get_int(
    h: OfxPropertySetHandle,
    name: *const c_char,
    index: c_int,
    value: *mut c_int,
) -> OfxStatus {
    if value.is_null() {
        return kOfxStatErrBadHandle;
    }
    get_one(h, name, index, |v, k| match v {
        Values::Int(i) => {
            *value = i[k];
            kOfxStatOK
        }
        Values::Double(d) => {
            *value = d[k] as c_int;
            kOfxStatOK
        }
        _ => kOfxStatErrValue,
    })
}

unsafe fn get_many<T>(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    values: *mut T,
    one: unsafe extern "C" fn(OfxPropertySetHandle, *const c_char, c_int, *mut T) -> OfxStatus,
) -> OfxStatus {
    if values.is_null() || count < 0 {
        return kOfxStatErrBadHandle;
    }
    for k in 0..count {
        let status = one(h, name, k, values.add(k as usize));
        if status != kOfxStatOK {
            return status;
        }
    }
    kOfxStatOK
}

pub(crate) unsafe extern "C" fn prop_get_pointer_n(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    values: *mut *mut c_void,
) -> OfxStatus {
    get_many(h, name, count, values, prop_get_pointer)
}
pub(crate) unsafe extern "C" fn prop_get_string_n(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    values: *mut *mut c_char,
) -> OfxStatus {
    get_many(h, name, count, values, prop_get_string)
}
pub(crate) unsafe extern "C" fn prop_get_double_n(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    values: *mut f64,
) -> OfxStatus {
    get_many(h, name, count, values, prop_get_double)
}
pub(crate) unsafe extern "C" fn prop_get_int_n(
    h: OfxPropertySetHandle,
    name: *const c_char,
    count: c_int,
    values: *mut c_int,
) -> OfxStatus {
    get_many(h, name, count, values, prop_get_int)
}
pub(crate) unsafe extern "C" fn prop_reset(h: OfxPropertySetHandle, name: *const c_char) -> OfxStatus {
    let Some(set) = PropertySet::from_handle(h) else { return kOfxStatErrBadHandle };
    if name.is_null() {
        return kOfxStatErrBadHandle;
    }
    if lock(&set.values).contains_key(CStr::from_ptr(name).to_bytes()) {
        kOfxStatOK
    } else {
        kOfxStatErrUnknown
    }
}
pub(crate) unsafe extern "C" fn prop_get_dimension(h: OfxPropertySetHandle, name: *const c_char, count: *mut c_int) -> OfxStatus {
    let Some(set) = PropertySet::from_handle(h) else { return kOfxStatErrBadHandle };
    if name.is_null() || count.is_null() {
        return kOfxStatErrBadHandle;
    }
    match lock(&set.values).get(CStr::from_ptr(name).to_bytes()) {
        Some(v) => {
            *count = v.len() as c_int;
            kOfxStatOK
        }
        None => kOfxStatErrUnknown,
    }
}

pub(crate) static PROPERTY_SUITE: OfxPropertySuiteV1 = OfxPropertySuiteV1 {
    propSetPointer: prop_set_pointer,
    propSetString: prop_set_string,
    propSetDouble: prop_set_double,
    propSetInt: prop_set_int,
    propSetPointerN: prop_set_pointer_n,
    propSetStringN: prop_set_string_n,
    propSetDoubleN: prop_set_double_n,
    propSetIntN: prop_set_int_n,
    propGetPointer: prop_get_pointer,
    propGetString: prop_get_string,
    propGetDouble: prop_get_double,
    propGetInt: prop_get_int,
    propGetPointerN: prop_get_pointer_n,
    propGetStringN: prop_get_string_n,
    propGetDoubleN: prop_get_double_n,
    propGetIntN: prop_get_int_n,
    propReset: prop_reset,
    propGetDimension: prop_get_dimension,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_as_the_suite_has_them() {
        let set = PropertySet::new();
        let h = set.handle();
        unsafe {
            assert_eq!(prop_set_int(h, c"a".as_ptr(), 2, 7), kOfxStatOK);
            let mut n = 0;
            assert_eq!(prop_get_dimension(h, c"a".as_ptr(), &mut n), kOfxStatOK);
            assert_eq!(n, 3);
            // A fraction into whole numbers, and back.
            assert_eq!(prop_set_double(h, c"a".as_ptr(), 0, 2.75), kOfxStatOK);
            let mut d = 0.0;
            assert_eq!(prop_get_double(h, c"a".as_ptr(), 0, &mut d), kOfxStatOK);
            assert_eq!(d, 2.0);
            // Text into a number is the wrong kind.
            assert_eq!(prop_set_string(h, c"a".as_ptr(), 0, c"x".as_ptr()), kOfxStatErrValue);
            let values = [c"one".as_ptr(), c"two".as_ptr()];
            assert_eq!(prop_set_string_n(h, c"s".as_ptr(), 2, values.as_ptr()), kOfxStatOK);
            let mut got: *mut c_char = std::ptr::null_mut();
            assert_eq!(prop_get_string(h, c"s".as_ptr(), 1, &mut got), kOfxStatOK);
            assert_eq!(CStr::from_ptr(got).to_str().unwrap(), "two");
            assert_eq!(prop_get_string(h, c"s".as_ptr(), 2, &mut got), kOfxStatErrBadIndex);
            assert_eq!(prop_get_string(h, c"missing".as_ptr(), 0, &mut got), kOfxStatErrUnknown);
            // Setting n values makes it n long.
            assert_eq!(prop_set_string_n(h, c"s".as_ptr(), 1, values.as_ptr()), kOfxStatOK);
            assert_eq!(set.dimension("s"), 1);
        }
        assert!(host_gaps().iter().any(|g| g == "property missing (on arguments)"));
    }
}
