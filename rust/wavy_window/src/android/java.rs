//! Java from Rust, as far as the window needs it: what Android has only there -- its
//! dialogs, its clipboard, its keyboard -- called through the table every thread of a
//! program there is given (JNI). The places in it are those of the NDK's jni.h.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicPtr, Ordering};

/// Something of Java's; null for none.
pub type Object = *mut c_void;
type Table = [*const c_void; 233];

/// What a call is given and gives back (jvalue).
#[derive(Clone, Copy)]
#[repr(C)]
pub union Value {
    pub z: u8,
    pub i: i32,
    pub j: i64,
    pub f: f32,
    pub l: Object,
    whole: u64,
}

impl Value {
    pub fn object(self) -> Object {
        // SAFETY: read as what every value is as wide as.
        unsafe { self.l }
    }
    pub fn int(self) -> i32 {
        // SAFETY: as above.
        unsafe { self.i }
    }
    pub fn long(self) -> i64 {
        // SAFETY: as above.
        unsafe { self.j }
    }
    pub fn float(self) -> f32 {
        // SAFETY: as above.
        unsafe { self.f }
    }
    pub fn yes(self) -> bool {
        // SAFETY: as above.
        unsafe { self.z != 0 }
    }
}

pub const NONE: Object = std::ptr::null_mut();

pub fn l(object: Object) -> Value {
    Value { l: object }
}
pub fn i(number: i32) -> Value {
    Value { i: number }
}
pub fn z(yes: bool) -> Value {
    Value { whole: u64::from(yes) }
}

/// One of the program's own calls that Java makes (JNINativeMethod).
#[repr(C)]
pub struct Native {
    pub name: *const c_char,
    pub how: *const c_char,
    pub call: *const c_void,
}

thread_local!(static WHY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });

/// What the last call of this thread's that threw said of it.
pub fn why() -> String {
    WHY.with(|w| w.borrow().clone())
}

/// The machine all of it runs in, and what loads the program's own classes.
static MACHINE: AtomicPtr<c_void> = AtomicPtr::new(NONE);
static LOADER: AtomicPtr<c_void> = AtomicPtr::new(NONE);

/// A thread that was let in is to say so when it ends: the machine stops the program else.
struct Attached;

impl Drop for Attached {
    fn drop(&mut self) {
        let machine = MACHINE.load(Ordering::Acquire);
        // SAFETY: DetachCurrentThread, on the thread that was attached.
        unsafe {
            let table = *machine.cast::<*const [*const c_void; 8]>();
            let detach: unsafe extern "C" fn(*mut c_void) -> c_int = std::mem::transmute((*table)[5]);
            detach(machine);
        }
    }
}

thread_local!(static ATTACHED: Attached = const { Attached });

/// A thread's own door to Java.
#[derive(Clone, Copy)]
pub struct Java(*mut *const Table);

/// The call at a place in the table, made with what follows.
macro_rules! call {
    ($java:expr, $place:literal, ($($kind:ty),*) $(-> $gives:ty)?, $($with:expr),*) => {{
        let call: unsafe extern "C" fn(*mut *const Table $(, $kind)*) $(-> $gives)? = std::mem::transmute((*(*$java.0))[$place]);
        call($java.0 $(, $with)*)
    }};
}

/// Remembers the machine. On the system's thread, before anything else here.
///
/// # Safety
/// `machine` is the JavaVM the system gave, `env` this thread's door to it.
pub unsafe fn begin(machine: *mut c_void, env: *mut c_void, activity: Object) {
    MACHINE.store(machine, Ordering::Release);
    let java = Java(env.cast());
    if LOADER.load(Ordering::Acquire).is_null() {
        if let Some(loader) = java.call(activity, c"getClassLoader", c"()Ljava/lang/ClassLoader;", &[]) {
            LOADER.store(java.keep(loader.object()), Ordering::Release);
        }
    }
}

/// `with` this thread's door to Java, and what it leaves lying there let go of. None
/// before there is any.
pub fn with<R>(what: impl FnOnce(Java) -> R) -> Option<R> {
    let machine = MACHINE.load(Ordering::Acquire);
    if machine.is_null() {
        return None;
    }
    // SAFETY: the machine's own table: GetEnv, else AttachCurrentThreadAsDaemon.
    unsafe {
        const VERSION: c_int = 0x0001_0006;
        let table = *machine.cast::<*const [*const c_void; 8]>();
        let mut env: *mut c_void = NONE;
        let get: unsafe extern "C" fn(*mut c_void, *mut *mut c_void, c_int) -> c_int = std::mem::transmute((*table)[6]);
        if get(machine, &mut env, VERSION) != 0 {
            let attach: unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut c_void) -> c_int = std::mem::transmute((*table)[7]);
            if attach(machine, &mut env, NONE) != 0 {
                return None;
            }
            ATTACHED.with(|_| ());
        }
        let java = Java(env.cast());
        call!(java, 19, (c_int) -> c_int, 32);
        let gives = what(java);
        call!(java, 20, (Object) -> Object, NONE);
        Some(gives)
    }
}

/// Something kept, as Java's own call that asked for it wants it: held only until it has it.
pub fn lent(object: Object) -> Object {
    let machine = MACHINE.load(Ordering::Acquire);
    if object.is_null() || machine.is_null() {
        return NONE;
    }
    // SAFETY: GetEnv on a thread Java called from, NewLocalRef.
    unsafe {
        let table = *machine.cast::<*const [*const c_void; 8]>();
        let mut env: *mut c_void = NONE;
        let get: unsafe extern "C" fn(*mut c_void, *mut *mut c_void, c_int) -> c_int = std::mem::transmute((*table)[6]);
        if get(machine, &mut env, 0x0001_0006) != 0 {
            return NONE;
        }
        let java = Java(env.cast());
        call!(java, 25, (Object) -> Object, object)
    }
}

impl Java {
    /// Whether the last call threw; what it threw is told in the system's log and gone, but
    /// for what it said (`why`).
    pub fn threw(self) -> bool {
        thread_local!(static ASKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        // SAFETY: ExceptionCheck, ExceptionOccurred, ExceptionDescribe, ExceptionClear.
        let thrown = unsafe {
            if call!(self, 228, () -> u8,) == 0 {
                return false;
            }
            let thrown = call!(self, 15, () -> Object,);
            call!(self, 16, (),);
            call!(self, 17, (),);
            thrown
        };
        // (Asked what it says it may throw again: once is enough.)
        if !ASKING.replace(true) {
            let said = self.said(thrown);
            WHY.with(|w| *w.borrow_mut() = said);
            ASKING.set(false);
        }
        self.drop(thrown);
        true
    }

    fn some(self, object: Object) -> Option<Object> {
        (!self.threw() && !object.is_null()).then_some(object)
    }

    /// One of the system's classes: "android/view/View".
    pub fn class(self, name: &CStr) -> Option<Object> {
        // SAFETY: FindClass.
        self.some(unsafe { call!(self, 6, (*const c_char) -> Object, name.as_ptr()) })
    }

    /// One of the program's own: "com.wavyflo.Heard".
    pub fn ours(self, name: &str) -> Option<Object> {
        let loader = LOADER.load(Ordering::Acquire);
        self.call(loader, c"loadClass", c"(Ljava/lang/String;)Ljava/lang/Class;", &[l(self.text(name))]).map(Value::object).filter(|c| !c.is_null())
    }

    /// `object`, held until the program ends.
    pub fn keep(self, object: Object) -> Object {
        // SAFETY: NewGlobalRef.
        unsafe { call!(self, 21, (Object) -> Object, object) }
    }

    /// Something this thread was given and needs no more: a loop would gather them.
    pub fn drop(self, object: Object) {
        if !object.is_null() {
            // SAFETY: DeleteLocalRef.
            unsafe { call!(self, 23, (Object), object) }
        }
    }

    /// Something kept let go of.
    pub fn let_go(self, object: Object) {
        if !object.is_null() {
            // SAFETY: DeleteGlobalRef, of what `keep` gave.
            unsafe { call!(self, 22, (Object), object) }
        }
    }

    /// `on.name(with...)`, `how` its signature. None where it threw or there is none such.
    pub fn call(self, on: Object, name: &CStr, how: &CStr, with: &[Value]) -> Option<Value> {
        if on.is_null() {
            return None;
        }
        // SAFETY: GetObjectClass, GetMethodID, DeleteLocalRef and the call of what the
        // signature says it gives, `with` what the signature says it takes.
        unsafe {
            let class = call!(self, 31, (Object) -> Object, on);
            let method = call!(self, 33, (Object, *const c_char, *const c_char) -> Object, class, name.as_ptr(), how.as_ptr());
            call!(self, 23, (Object), class);
            let method = self.some(method)?;
            let with = with.as_ptr();
            let gives = match gives(how) {
                b'V' => {
                    call!(self, 63, (Object, Object, *const Value), on, method, with);
                    Value { whole: 0 }
                }
                b'Z' => Value { whole: u64::from(call!(self, 39, (Object, Object, *const Value) -> u8, on, method, with)) },
                b'I' => Value { i: call!(self, 51, (Object, Object, *const Value) -> i32, on, method, with) },
                b'J' => Value { j: call!(self, 54, (Object, Object, *const Value) -> i64, on, method, with) },
                b'F' => Value { f: call!(self, 57, (Object, Object, *const Value) -> f32, on, method, with) },
                _ => Value { l: call!(self, 36, (Object, Object, *const Value) -> Object, on, method, with) },
            };
            (!self.threw()).then_some(gives)
        }
    }

    /// The object `call` gives, where it gives one.
    pub fn get(self, on: Object, name: &CStr, how: &CStr, with: &[Value]) -> Option<Object> {
        self.call(on, name, how, with).map(Value::object).filter(|o| !o.is_null())
    }

    /// `Class.name(with...)`, of one of the system's classes.
    pub fn call_static(self, class: &CStr, name: &CStr, how: &CStr, with: &[Value]) -> Option<Value> {
        let class = self.class(class)?;
        // SAFETY: GetStaticMethodID and the call, as above.
        unsafe {
            let method = call!(self, 113, (Object, *const c_char, *const c_char) -> Object, class, name.as_ptr(), how.as_ptr());
            let method = self.some(method)?;
            let with = with.as_ptr();
            let gives = match gives(how) {
                b'V' => {
                    call!(self, 143, (Object, Object, *const Value), class, method, with);
                    Value { whole: 0 }
                }
                b'Z' => Value { whole: u64::from(call!(self, 119, (Object, Object, *const Value) -> u8, class, method, with)) },
                b'I' => Value { i: call!(self, 131, (Object, Object, *const Value) -> i32, class, method, with) },
                b'J' => Value { j: call!(self, 134, (Object, Object, *const Value) -> i64, class, method, with) },
                _ => Value { l: call!(self, 116, (Object, Object, *const Value) -> Object, class, method, with) },
            };
            (!self.threw()).then_some(gives)
        }
    }

    /// A class's constant: a number or a text.
    pub fn constant(self, class: &CStr, name: &CStr, kind: &CStr) -> Option<Value> {
        let class = self.class(class)?;
        // SAFETY: GetStaticFieldID, GetStaticIntField, GetStaticObjectField.
        unsafe {
            let field = call!(self, 144, (Object, *const c_char, *const c_char) -> Object, class, name.as_ptr(), kind.as_ptr());
            let field = self.some(field)?;
            Some(match kind.to_bytes()[0] {
                b'I' => Value { i: call!(self, 150, (Object, Object) -> i32, class, field) },
                _ => Value { l: call!(self, 145, (Object, Object) -> Object, class, field) },
            })
        }
    }

    /// The number `on` has under `name`; and set.
    pub fn number(self, on: Object, name: &CStr) -> Option<i32> {
        let field = self.field(on, name)?;
        // SAFETY: GetIntField, of a field that is one.
        Some(unsafe { call!(self, 100, (Object, Object) -> i32, on, field) })
    }
    pub fn set_number(self, on: Object, name: &CStr, number: i32) {
        if let Some(field) = self.field(on, name) {
            // SAFETY: SetIntField, as above.
            unsafe { call!(self, 109, (Object, Object, i32), on, field, number) }
        }
    }
    /// The same of a number with a point.
    pub fn real(self, on: Object, name: &CStr) -> Option<f32> {
        let field = self.field_of(on, name, c"F")?;
        // SAFETY: GetFloatField, of a field that is one.
        Some(unsafe { call!(self, 102, (Object, Object) -> f32, on, field) })
    }
    fn field(self, on: Object, name: &CStr) -> Option<Object> {
        self.field_of(on, name, c"I")
    }
    fn field_of(self, on: Object, name: &CStr, kind: &CStr) -> Option<Object> {
        if on.is_null() {
            return None;
        }
        // SAFETY: GetObjectClass, GetFieldID.
        self.some(unsafe {
            let class = call!(self, 31, (Object) -> Object, on);
            call!(self, 94, (Object, *const c_char, *const c_char) -> Object, class, name.as_ptr(), kind.as_ptr())
        })
    }

    /// `new Class(with...)`.
    pub fn new(self, class: Object, how: &CStr, with: &[Value]) -> Option<Object> {
        // SAFETY: GetMethodID of what makes one, NewObject.
        unsafe {
            let method = call!(self, 33, (Object, *const c_char, *const c_char) -> Object, class, c"<init>".as_ptr(), how.as_ptr());
            let method = self.some(method)?;
            self.some(call!(self, 30, (Object, Object, *const Value) -> Object, class, method, with.as_ptr()))
        }
    }

    pub fn text(self, text: &str) -> Object {
        let units: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: NewString, with as many units as said.
        unsafe { call!(self, 163, (*const u16, c_int) -> Object, units.as_ptr(), units.len() as c_int) }
    }

    /// What a text of Java's says (or whatever else there says itself as one).
    pub fn said(self, text: Object) -> String {
        let Some(text) = self.get(text, c"toString", c"()Ljava/lang/String;", &[]) else { return String::new() };
        // SAFETY: GetStringLength, GetStringRegion into as much room as that.
        unsafe {
            let count = call!(self, 164, (Object) -> c_int, text);
            let mut units = vec![0u16; count.max(0) as usize];
            call!(self, 220, (Object, c_int, c_int, *mut u16), text, 0, count, units.as_mut_ptr());
            String::from_utf16_lossy(&units)
        }
    }

    /// An array of texts.
    pub fn texts(self, all: &[String]) -> Option<Object> {
        self.array(self.class(c"java/lang/String")?, all.iter().map(|one| self.text(one)))
    }

    /// An array of what is of `class`.
    pub fn array(self, class: Object, all: impl ExactSizeIterator<Item = Object>) -> Option<Object> {
        // SAFETY: NewObjectArray, SetObjectArrayElement within it.
        unsafe {
            let array = self.some(call!(self, 172, (c_int, Object, Object) -> Object, all.len() as c_int, class, NONE))?;
            for (k, one) in all.enumerate() {
                call!(self, 174, (Object, c_int, Object), array, k as c_int, one);
            }
            Some(array)
        }
    }

    /// An array of bytes.
    pub fn bytes(self, all: &[u8]) -> Option<Object> {
        // SAFETY: NewByteArray, SetByteArrayRegion within it.
        unsafe {
            let array = self.some(call!(self, 176, (c_int) -> Object, all.len() as c_int))?;
            call!(self, 208, (Object, c_int, c_int, *const u8), array, 0, all.len() as c_int, all.as_ptr());
            Some(array)
        }
    }
    /// The first `count` of the bytes one holds.
    pub fn held_of(self, array: Object, count: usize) -> Vec<u8> {
        // SAFETY: GetArrayLength, GetByteArrayRegion into as much room as that.
        unsafe {
            let count = count.min(call!(self, 171, (Object) -> c_int, array).max(0) as usize);
            let mut all = vec![0u8; count];
            call!(self, 200, (Object, c_int, c_int, *mut u8), array, 0, count as c_int, all.as_mut_ptr());
            all
        }
    }

    /// The program's own calls given to `class`, which only names them.
    pub fn answer(self, class: Object, all: &[Native]) -> bool {
        // SAFETY: RegisterNatives, with calls of the signatures named.
        let told = unsafe { call!(self, 215, (Object, *const Native, c_int) -> c_int, class, all.as_ptr(), all.len() as c_int) };
        !self.threw() && told == 0
    }
}

/// What a signature says the call gives.
fn gives(how: &CStr) -> u8 {
    let how = how.to_bytes();
    how.iter().position(|&b| b == b')').and_then(|at| how.get(at + 1)).copied().unwrap_or(b'V')
}
