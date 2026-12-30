//! The OpenFX C interface this host speaks, written out by hand from the
//! standard's headers (third_party/openfx/include: ofxCore.h, ofxProperty.h,
//! ofxImageEffect.h, ofxParam.h, ofxParametricParam.h, ofxMemory.h,
//! ofxMultiThread.h, ofxMessage.h, ofxProgress.h, ofxTimeLine.h,
//! ofxInteract.h, ofxGPURender.h): the handles, the structs a plug-in and
//! the host hand each other, the layout of each suite, and the names both
//! sides agree on. The names are the headers' own, so they can be looked up
//! there.
//!
//! The suite functions the headers declare with C varargs (a parameter's
//! value, a message's format) are declared here as the fixed-arity functions
//! this host implements them as (suites.rs): Rust cannot define a C-variadic
//! function, and on 64-bit Windows a variadic call passes its arguments in
//! the same places a fixed one does.
#![allow(non_upper_case_globals, non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::{c_char, c_int, c_uint, c_void, CStr};

pub type OfxStatus = c_int;
pub type OfxTime = f64;

// Handles: opaque to the plug-in, the address of one of this host's objects.
pub type OfxPropertySetHandle = *mut c_void;
pub type OfxImageEffectHandle = *mut c_void;
pub type OfxParamSetHandle = *mut c_void;
pub type OfxParamHandle = *mut c_void;
pub type OfxImageClipHandle = *mut c_void;
pub type OfxImageMemoryHandle = *mut c_void;
pub type OfxMutexHandle = *mut c_void;
pub type OfxInteractHandle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct OfxRectD {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct OfxRangeD {
    pub min: f64,
    pub max: f64,
}

/// A plug-in's one way in: an action, the object it is about, and its
/// arguments in and out.
pub type OfxPluginEntryPoint = unsafe extern "C" fn(
    action: *const c_char,
    handle: *const c_void,
    in_args: OfxPropertySetHandle,
    out_args: OfxPropertySetHandle,
) -> OfxStatus;

pub type FetchSuite = unsafe extern "C" fn(host: OfxPropertySetHandle, name: *const c_char, version: c_int) -> *const c_void;

/// What the host hands every plug-in (setHost): its properties, and the
/// function that fetches its suites.
#[repr(C)]
pub struct OfxHost {
    pub host: OfxPropertySetHandle,
    pub fetchSuite: FetchSuite,
}

/// What a bundle says of each plug-in in it (OfxGetPlugin).
#[repr(C)]
pub struct OfxPlugin {
    pub pluginApi: *const c_char,
    pub apiVersion: c_int,
    pub pluginIdentifier: *const c_char,
    pub pluginVersionMajor: c_uint,
    pub pluginVersionMinor: c_uint,
    pub setHost: Option<unsafe extern "C" fn(host: *mut OfxHost)>,
    pub mainEntry: Option<OfxPluginEntryPoint>,
}

/// A bundle's own OfxSetHost, where it exports one: the host for all its
/// plug-ins at once.
pub type SetHostAll = unsafe extern "C" fn(host: *const OfxHost) -> OfxStatus;
pub type GetNumberOfPlugins = unsafe extern "C" fn() -> c_int;
pub type GetPlugin = unsafe extern "C" fn(nth: c_int) -> *mut OfxPlugin;

type H = OfxPropertySetHandle;
type Name = *const c_char;

#[repr(C)]
pub struct OfxPropertySuiteV1 {
    pub propSetPointer: unsafe extern "C" fn(H, Name, c_int, *mut c_void) -> OfxStatus,
    pub propSetString: unsafe extern "C" fn(H, Name, c_int, *const c_char) -> OfxStatus,
    pub propSetDouble: unsafe extern "C" fn(H, Name, c_int, f64) -> OfxStatus,
    pub propSetInt: unsafe extern "C" fn(H, Name, c_int, c_int) -> OfxStatus,
    pub propSetPointerN: unsafe extern "C" fn(H, Name, c_int, *const *mut c_void) -> OfxStatus,
    pub propSetStringN: unsafe extern "C" fn(H, Name, c_int, *const *const c_char) -> OfxStatus,
    pub propSetDoubleN: unsafe extern "C" fn(H, Name, c_int, *const f64) -> OfxStatus,
    pub propSetIntN: unsafe extern "C" fn(H, Name, c_int, *const c_int) -> OfxStatus,
    pub propGetPointer: unsafe extern "C" fn(H, Name, c_int, *mut *mut c_void) -> OfxStatus,
    pub propGetString: unsafe extern "C" fn(H, Name, c_int, *mut *mut c_char) -> OfxStatus,
    pub propGetDouble: unsafe extern "C" fn(H, Name, c_int, *mut f64) -> OfxStatus,
    pub propGetInt: unsafe extern "C" fn(H, Name, c_int, *mut c_int) -> OfxStatus,
    pub propGetPointerN: unsafe extern "C" fn(H, Name, c_int, *mut *mut c_void) -> OfxStatus,
    pub propGetStringN: unsafe extern "C" fn(H, Name, c_int, *mut *mut c_char) -> OfxStatus,
    pub propGetDoubleN: unsafe extern "C" fn(H, Name, c_int, *mut f64) -> OfxStatus,
    pub propGetIntN: unsafe extern "C" fn(H, Name, c_int, *mut c_int) -> OfxStatus,
    pub propReset: unsafe extern "C" fn(H, Name) -> OfxStatus,
    pub propGetDimension: unsafe extern "C" fn(H, Name, *mut c_int) -> OfxStatus,
}

#[repr(C)]
pub struct OfxImageEffectSuiteV1 {
    pub getPropertySet: unsafe extern "C" fn(OfxImageEffectHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub getParamSet: unsafe extern "C" fn(OfxImageEffectHandle, *mut OfxParamSetHandle) -> OfxStatus,
    pub clipDefine: unsafe extern "C" fn(OfxImageEffectHandle, Name, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipGetHandle:
        unsafe extern "C" fn(OfxImageEffectHandle, Name, *mut OfxImageClipHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipGetPropertySet: unsafe extern "C" fn(OfxImageClipHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipGetImage:
        unsafe extern "C" fn(OfxImageClipHandle, OfxTime, *const OfxRectD, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipReleaseImage: unsafe extern "C" fn(OfxPropertySetHandle) -> OfxStatus,
    pub clipGetRegionOfDefinition: unsafe extern "C" fn(OfxImageClipHandle, OfxTime, *mut OfxRectD) -> OfxStatus,
    pub abort: unsafe extern "C" fn(OfxImageEffectHandle) -> c_int,
    pub imageMemoryAlloc: unsafe extern "C" fn(OfxImageEffectHandle, usize, *mut OfxImageMemoryHandle) -> OfxStatus,
    pub imageMemoryFree: unsafe extern "C" fn(OfxImageMemoryHandle) -> OfxStatus,
    pub imageMemoryLock: unsafe extern "C" fn(OfxImageMemoryHandle, *mut *mut c_void) -> OfxStatus,
    pub imageMemoryUnlock: unsafe extern "C" fn(OfxImageMemoryHandle) -> OfxStatus,
}

/// The parameter suite. Its value functions are C-variadic in the header
/// (`paramGetValue(handle, ...)`); here each takes the fixed arguments and
/// then four 64-bit slots, the most any parameter's value takes (an RGBA
/// colour's four pointers or four doubles). A slot holds a pointer, an int in
/// its low half, or a double's bits: a double passed to a variadic function
/// on 64-bit Windows is in the integer register as well, or on the stack as
/// its eight bytes.
#[repr(C)]
pub struct OfxParameterSuiteV1 {
    pub paramDefine: unsafe extern "C" fn(OfxParamSetHandle, Name, Name, *mut OfxPropertySetHandle) -> OfxStatus,
    pub paramGetHandle:
        unsafe extern "C" fn(OfxParamSetHandle, Name, *mut OfxParamHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub paramSetGetPropertySet: unsafe extern "C" fn(OfxParamSetHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub paramGetPropertySet: unsafe extern "C" fn(OfxParamHandle, *mut OfxPropertySetHandle) -> OfxStatus,
    pub paramGetValue: unsafe extern "C" fn(OfxParamHandle, u64, u64, u64, u64) -> OfxStatus,
    pub paramGetValueAtTime: unsafe extern "C" fn(OfxParamHandle, OfxTime, u64, u64, u64, u64) -> OfxStatus,
    pub paramGetDerivative: unsafe extern "C" fn(OfxParamHandle, OfxTime, u64, u64, u64, u64) -> OfxStatus,
    pub paramGetIntegral: unsafe extern "C" fn(OfxParamHandle, OfxTime, OfxTime, u64, u64, u64, u64) -> OfxStatus,
    pub paramSetValue: unsafe extern "C" fn(OfxParamHandle, u64, u64, u64, u64) -> OfxStatus,
    pub paramSetValueAtTime: unsafe extern "C" fn(OfxParamHandle, OfxTime, u64, u64, u64, u64) -> OfxStatus,
    pub paramGetNumKeys: unsafe extern "C" fn(OfxParamHandle, *mut c_uint) -> OfxStatus,
    pub paramGetKeyTime: unsafe extern "C" fn(OfxParamHandle, c_uint, *mut OfxTime) -> OfxStatus,
    pub paramGetKeyIndex: unsafe extern "C" fn(OfxParamHandle, OfxTime, c_int, *mut c_int) -> OfxStatus,
    pub paramDeleteKey: unsafe extern "C" fn(OfxParamHandle, OfxTime) -> OfxStatus,
    pub paramDeleteAllKeys: unsafe extern "C" fn(OfxParamHandle) -> OfxStatus,
    pub paramCopy: unsafe extern "C" fn(OfxParamHandle, OfxParamHandle, OfxTime, *const OfxRangeD) -> OfxStatus,
    pub paramEditBegin: unsafe extern "C" fn(OfxParamSetHandle, Name) -> OfxStatus,
    pub paramEditEnd: unsafe extern "C" fn(OfxParamSetHandle) -> OfxStatus,
}

#[repr(C)]
pub struct OfxMemorySuiteV1 {
    pub memoryAlloc: unsafe extern "C" fn(*mut c_void, usize, *mut *mut c_void) -> OfxStatus,
    pub memoryFree: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
}

pub type OfxThreadFunctionV1 = unsafe extern "C" fn(index: c_uint, count: c_uint, argument: *mut c_void);

#[repr(C)]
pub struct OfxMultiThreadSuiteV1 {
    pub multiThread: unsafe extern "C" fn(Option<OfxThreadFunctionV1>, c_uint, *mut c_void) -> OfxStatus,
    pub multiThreadNumCPUs: unsafe extern "C" fn(*mut c_uint) -> OfxStatus,
    pub multiThreadIndex: unsafe extern "C" fn(*mut c_uint) -> OfxStatus,
    pub multiThreadIsSpawnedThread: unsafe extern "C" fn() -> c_int,
    pub mutexCreate: unsafe extern "C" fn(*mut OfxMutexHandle, c_int) -> OfxStatus,
    pub mutexDestroy: unsafe extern "C" fn(OfxMutexHandle) -> OfxStatus,
    pub mutexLock: unsafe extern "C" fn(OfxMutexHandle) -> OfxStatus,
    pub mutexUnLock: unsafe extern "C" fn(OfxMutexHandle) -> OfxStatus,
    pub mutexTryLock: unsafe extern "C" fn(OfxMutexHandle) -> OfxStatus,
}

/// A message's format is printf's, its arguments C varargs: here the four
/// fixed arguments and then eight 64-bit slots (fmt.rs reads them).
pub type MessageFn = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_char,
    *const c_char,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
) -> OfxStatus;

#[repr(C)]
pub struct OfxMessageSuiteV1 {
    pub message: MessageFn,
}

#[repr(C)]
pub struct OfxMessageSuiteV2 {
    pub message: MessageFn,
    pub setPersistentMessage: MessageFn,
    pub clearPersistentMessage: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
}

#[repr(C)]
pub struct OfxProgressSuiteV1 {
    pub progressStart: unsafe extern "C" fn(*mut c_void, *const c_char) -> OfxStatus,
    pub progressUpdate: unsafe extern "C" fn(*mut c_void, f64) -> OfxStatus,
    pub progressEnd: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
}

#[repr(C)]
pub struct OfxProgressSuiteV2 {
    pub progressStart: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> OfxStatus,
    pub progressUpdate: unsafe extern "C" fn(*mut c_void, f64) -> OfxStatus,
    pub progressEnd: unsafe extern "C" fn(*mut c_void) -> OfxStatus,
}

#[repr(C)]
pub struct OfxInteractSuiteV1 {
    pub interactSwapBuffers: unsafe extern "C" fn(OfxInteractHandle) -> OfxStatus,
    pub interactRedraw: unsafe extern "C" fn(OfxInteractHandle) -> OfxStatus,
    pub interactGetPropertySet: unsafe extern "C" fn(OfxInteractHandle, *mut OfxPropertySetHandle) -> OfxStatus,
}

#[repr(C)]
pub struct OfxParametricParameterSuiteV1 {
    pub parametricParamGetValue: unsafe extern "C" fn(OfxParamHandle, c_int, OfxTime, f64, *mut f64) -> OfxStatus,
    pub parametricParamGetNControlPoints: unsafe extern "C" fn(OfxParamHandle, c_int, f64, *mut c_int) -> OfxStatus,
    pub parametricParamGetNthControlPoint:
        unsafe extern "C" fn(OfxParamHandle, c_int, f64, c_int, *mut f64, *mut f64) -> OfxStatus,
    pub parametricParamSetNthControlPoint:
        unsafe extern "C" fn(OfxParamHandle, c_int, f64, c_int, f64, f64, bool) -> OfxStatus,
    pub parametricParamAddControlPoint: unsafe extern "C" fn(OfxParamHandle, c_int, f64, f64, f64, bool) -> OfxStatus,
    pub parametricParamDeleteControlPoint: unsafe extern "C" fn(OfxParamHandle, c_int, c_int) -> OfxStatus,
    pub parametricParamDeleteAllControlPoints: unsafe extern "C" fn(OfxParamHandle, c_int) -> OfxStatus,
}

#[repr(C)]
pub struct OfxTimeLineSuiteV1 {
    pub getTime: unsafe extern "C" fn(*mut c_void, *mut f64) -> OfxStatus,
    pub gotoTime: unsafe extern "C" fn(*mut c_void, f64) -> OfxStatus,
    pub getTimeBounds: unsafe extern "C" fn(*mut c_void, *mut f64, *mut f64) -> OfxStatus,
}

#[repr(C)]
pub struct OfxImageEffectOpenGLRenderSuiteV1 {
    pub clipLoadTexture:
        unsafe extern "C" fn(OfxImageClipHandle, OfxTime, *const c_char, *const OfxRectD, *mut OfxPropertySetHandle) -> OfxStatus,
    pub clipFreeTexture: unsafe extern "C" fn(OfxPropertySetHandle) -> OfxStatus,
    pub flushResources: unsafe extern "C" fn() -> OfxStatus,
}

// Status codes.
pub const kOfxStatOK: OfxStatus = 0;
pub const kOfxStatFailed: OfxStatus = 1;
pub const kOfxStatErrFatal: OfxStatus = 2;
pub const kOfxStatErrUnknown: OfxStatus = 3;
pub const kOfxStatErrMissingHostFeature: OfxStatus = 4;
pub const kOfxStatErrUnsupported: OfxStatus = 5;
pub const kOfxStatErrExists: OfxStatus = 6;
pub const kOfxStatErrFormat: OfxStatus = 7;
pub const kOfxStatErrMemory: OfxStatus = 8;
pub const kOfxStatErrBadHandle: OfxStatus = 9;
pub const kOfxStatErrBadIndex: OfxStatus = 10;
pub const kOfxStatErrValue: OfxStatus = 11;
pub const kOfxStatReplyYes: OfxStatus = 12;
pub const kOfxStatReplyNo: OfxStatus = 13;
pub const kOfxStatReplyDefault: OfxStatus = 14;

// Actions, as handed to a plug-in's main entry.
pub const kOfxActionLoad: &CStr = c"OfxActionLoad";
pub const kOfxActionDescribe: &CStr = c"OfxActionDescribe";
pub const kOfxActionUnload: &CStr = c"OfxActionUnload";
pub const kOfxActionCreateInstance: &CStr = c"OfxActionCreateInstance";
pub const kOfxActionDestroyInstance: &CStr = c"OfxActionDestroyInstance";
pub const kOfxActionBeginInstanceChanged: &CStr = c"OfxActionBeginInstanceChanged";
pub const kOfxActionInstanceChanged: &CStr = c"OfxActionInstanceChanged";
pub const kOfxActionEndInstanceChanged: &CStr = c"OfxActionEndInstanceChanged";
pub const kOfxImageEffectActionDescribeInContext: &CStr = c"OfxImageEffectActionDescribeInContext";
pub const kOfxImageEffectActionGetClipPreferences: &CStr = c"OfxImageEffectActionGetClipPreferences";
pub const kOfxImageEffectActionGetRegionOfDefinition: &CStr = c"OfxImageEffectActionGetRegionOfDefinition";
pub const kOfxImageEffectActionIsIdentity: &CStr = c"OfxImageEffectActionIsIdentity";
pub const kOfxImageEffectActionBeginSequenceRender: &CStr = c"OfxImageEffectActionBeginSequenceRender";
pub const kOfxImageEffectActionRender: &CStr = c"OfxImageEffectActionRender";
pub const kOfxImageEffectActionEndSequenceRender: &CStr = c"OfxImageEffectActionEndSequenceRender";

// Suites.
pub const kOfxPropertySuite: &str = "OfxPropertySuite";
pub const kOfxImageEffectSuite: &str = "OfxImageEffectSuite";
pub const kOfxParameterSuite: &str = "OfxParameterSuite";
pub const kOfxMemorySuite: &str = "OfxMemorySuite";
pub const kOfxMultiThreadSuite: &str = "OfxMultiThreadSuite";
pub const kOfxMessageSuite: &str = "OfxMessageSuite";
pub const kOfxProgressSuite: &str = "OfxProgressSuite";
pub const kOfxInteractSuite: &str = "OfxInteractSuite";
pub const kOfxParametricParameterSuite: &str = "OfxParametricParameterSuite";
pub const kOfxTimeLineSuite: &str = "OfxTimeLineSuite";
pub const kOfxOpenGLRenderSuite: &str = "OfxImageEffectOpenGLRenderSuite";

// Names: of properties, their values, parameter types, contexts and clips.
pub const kOfxBitDepthByte: &str = "OfxBitDepthByte";
pub const kOfxBitDepthFloat: &str = "OfxBitDepthFloat";
pub const kOfxBitDepthShort: &str = "OfxBitDepthShort";
pub const kOfxChangeUserEdited: &str = "OfxChangeUserEdited";
pub const kOfxHostNativeOriginBottomLeft: &str = "kOfxImageEffectHostPropNativeOriginBottomLeft";
pub const kOfxImageClipPropConnected: &str = "OfxImageClipPropConnected";
pub const kOfxImageClipPropContinuousSamples: &str = "OfxImageClipPropContinuousSamples";
pub const kOfxImageClipPropFieldExtraction: &str = "OfxImageClipPropFieldExtraction";
pub const kOfxImageClipPropFieldOrder: &str = "OfxImageClipPropFieldOrder";
pub const kOfxImageClipPropIsMask: &str = "OfxImageClipPropIsMask";
pub const kOfxImageClipPropOptional: &str = "OfxImageClipPropOptional";
pub const kOfxImageClipPropUnmappedComponents: &str = "OfxImageClipPropUnmappedComponents";
pub const kOfxImageClipPropUnmappedPixelDepth: &str = "OfxImageClipPropUnmappedPixelDepth";
pub const kOfxImageComponentRGBA: &str = "OfxImageComponentRGBA";
pub const kOfxImageEffectContextFilter: &str = "OfxImageEffectContextFilter";
pub const kOfxImageEffectContextGeneral: &str = "OfxImageEffectContextGeneral";
pub const kOfxImageEffectContextGenerator: &str = "OfxImageEffectContextGenerator";
pub const kOfxImageEffectContextRetimer: &str = "OfxImageEffectContextRetimer";
pub const kOfxImageEffectContextTransition: &str = "OfxImageEffectContextTransition";
pub const kOfxImageEffectFrameVarying: &str = "OfxImageEffectFrameVarying";
pub const kOfxImageEffectHostPropIsBackground: &str = "OfxImageEffectHostPropIsBackground";
pub const kOfxImageEffectHostPropNativeOrigin: &str = "OfxImageEffectHostPropNativeOrigin";
pub const kOfxImageEffectInstancePropEffectDuration: &str = "OfxImageEffectInstancePropEffectDuration";
pub const kOfxImageEffectInstancePropSequentialRender: &str = "OfxImageEffectInstancePropSequentialRender";
pub const kOfxImageEffectOutputClipName: &str = "Output";
pub const kOfxImageEffectPluginApi: &str = "OfxImageEffectPluginAPI";
pub const kOfxImageEffectPluginPropFieldRenderTwiceAlways: &str = "OfxImageEffectPluginPropFieldRenderTwiceAlways";
pub const kOfxImageEffectPluginPropGrouping: &str = "OfxImageEffectPluginPropGrouping";
pub const kOfxImageEffectPluginPropHostFrameThreading: &str = "OfxImageEffectPluginPropHostFrameThreading";
pub const kOfxImageEffectPluginPropOverlayInteractV1: &str = "OfxImageEffectPluginPropOverlayInteractV1";
pub const kOfxImageEffectPluginPropSingleInstance: &str = "OfxImageEffectPluginPropSingleInstance";
pub const kOfxImageEffectPluginRenderThreadSafety: &str = "OfxImageEffectPluginRenderThreadSafety";
pub const kOfxImageEffectPropCPURenderSupported: &str = "OfxImageEffectPropCPURenderSupported";
pub const kOfxImageEffectPropClipPreferencesSlaveParam: &str = "OfxImageEffectPropClipPreferencesSlaveParam";
pub const kOfxImageEffectPropComponents: &str = "OfxImageEffectPropComponents";
pub const kOfxImageEffectPropContext: &str = "OfxImageEffectPropContext";
pub const kOfxImageEffectPropCudaEnabled: &str = "OfxImageEffectPropCudaEnabled";
pub const kOfxImageEffectPropCudaRenderSupported: &str = "OfxImageEffectPropCudaRenderSupported";
pub const kOfxImageEffectPropCudaStream: &str = "OfxImageEffectPropCudaStream";
pub const kOfxImageEffectPropCudaStreamSupported: &str = "OfxImageEffectPropCudaStreamSupported";
pub const kOfxImageEffectPropFieldToRender: &str = "OfxImageEffectPropFieldToRender";
pub const kOfxImageEffectPropFrameRange: &str = "OfxImageEffectPropFrameRange";
pub const kOfxImageEffectPropFrameRate: &str = "OfxImageEffectPropFrameRate";
pub const kOfxImageEffectPropFrameStep: &str = "OfxImageEffectPropFrameStep";
pub const kOfxImageEffectPropInteractiveRenderStatus: &str = "OfxImageEffectPropInteractiveRenderStatus";
pub const kOfxImageEffectPropMetalCommandQueue: &str = "OfxImageEffectPropMetalCommandQueue";
pub const kOfxImageEffectPropMetalEnabled: &str = "OfxImageEffectPropMetalEnabled";
pub const kOfxImageEffectPropMetalRenderSupported: &str = "OfxImageEffectPropMetalRenderSupported";
pub const kOfxImageEffectPropOpenCLCommandQueue: &str = "OfxImageEffectPropOpenCLCommandQueue";
pub const kOfxImageEffectPropOpenCLEnabled: &str = "OfxImageEffectPropOpenCLEnabled";
pub const kOfxImageEffectPropOpenCLImage: &str = "OfxImageEffectPropOpenCLImage";
pub const kOfxImageEffectPropOpenCLRenderSupported: &str = "OfxImageEffectPropOpenCLRenderSupported";
pub const kOfxImageEffectPropOpenGLEnabled: &str = "OfxImageEffectPropOpenGLEnabled";
pub const kOfxImageEffectPropOpenGLRenderSupported: &str = "OfxImageEffectPropOpenGLRenderSupported";
pub const kOfxImageEffectPropPixelDepth: &str = "OfxImageEffectPropPixelDepth";
pub const kOfxImageEffectPropPluginHandle: &str = "OfxImageEffectPropPluginHandle";
pub const kOfxImageEffectPropPreMultiplication: &str = "OfxImageEffectPropPreMultiplication";
pub const kOfxImageEffectPropProjectExtent: &str = "OfxImageEffectPropProjectExtent";
pub const kOfxImageEffectPropProjectOffset: &str = "OfxImageEffectPropProjectOffset";
pub const kOfxImageEffectPropProjectPixelAspectRatio: &str = "OfxImageEffectPropPixelAspectRatio";
pub const kOfxImageEffectPropProjectSize: &str = "OfxImageEffectPropProjectSize";
pub const kOfxImageEffectPropRegionOfDefinition: &str = "OfxImageEffectPropRegionOfDefinition";
pub const kOfxImageEffectPropRenderQualityDraft: &str = "OfxImageEffectPropRenderQualityDraft";
pub const kOfxImageEffectPropRenderScale: &str = "OfxImageEffectPropRenderScale";
pub const kOfxImageEffectPropRenderWindow: &str = "OfxImageEffectPropRenderWindow";
pub const kOfxImageEffectPropSequentialRenderStatus: &str = "OfxImageEffectPropSequentialRenderStatus";
pub const kOfxImageEffectPropSetableFielding: &str = "OfxImageEffectPropSetableFielding";
pub const kOfxImageEffectPropSetableFrameRate: &str = "OfxImageEffectPropSetableFrameRate";
pub const kOfxImageEffectPropSupportedComponents: &str = "OfxImageEffectPropSupportedComponents";
pub const kOfxImageEffectPropSupportedContexts: &str = "OfxImageEffectPropSupportedContexts";
pub const kOfxImageEffectPropSupportedPixelDepths: &str = "OfxImageEffectPropSupportedPixelDepths";
pub const kOfxImageEffectPropSupportsMultiResolution: &str = "OfxImageEffectPropSupportsMultiResolution";
pub const kOfxImageEffectPropSupportsMultipleClipDepths: &str = "OfxImageEffectPropMultipleClipDepths";
pub const kOfxImageEffectPropSupportsMultipleClipPARs: &str = "OfxImageEffectPropSupportsMultipleClipPARs";
pub const kOfxImageEffectPropSupportsOverlays: &str = "OfxImageEffectPropSupportsOverlays";
pub const kOfxImageEffectPropSupportsTiles: &str = "OfxImageEffectPropSupportsTiles";
pub const kOfxImageEffectPropTemporalClipAccess: &str = "OfxImageEffectPropTemporalClipAccess";
pub const kOfxImageEffectPropUnmappedFrameRange: &str = "OfxImageEffectPropUnmappedFrameRange";
pub const kOfxImageEffectPropUnmappedFrameRate: &str = "OfxImageEffectPropUnmappedFrameRate";
pub const kOfxImageEffectRenderInstanceSafe: &str = "OfxImageEffectRenderInstanceSafe";
pub const kOfxImageEffectRenderUnsafe: &str = "OfxImageEffectRenderUnsafe";
pub const kOfxImageEffectRetimerParamName: &str = "SourceTime";
pub const kOfxImageEffectSimpleSourceClipName: &str = "Source";
pub const kOfxImageEffectTransitionParamName: &str = "Transition";
pub const kOfxImageEffectTransitionSourceFromClipName: &str = "SourceFrom";
pub const kOfxImageEffectTransitionSourceToClipName: &str = "SourceTo";
pub const kOfxImageFieldDoubled: &str = "OfxFieldDoubled";
pub const kOfxImageFieldNone: &str = "OfxFieldNone";
pub const kOfxImagePreMultiplied: &str = "OfxImageAlphaPremultiplied";
pub const kOfxImagePropBounds: &str = "OfxImagePropBounds";
pub const kOfxImagePropData: &str = "OfxImagePropData";
pub const kOfxImagePropField: &str = "OfxImagePropField";
pub const kOfxImagePropPixelAspectRatio: &str = "OfxImagePropPixelAspectRatio";
pub const kOfxImagePropRegionOfDefinition: &str = "OfxImagePropRegionOfDefinition";
pub const kOfxImagePropRowBytes: &str = "OfxImagePropRowBytes";
pub const kOfxImagePropUniqueIdentifier: &str = "OfxImagePropUniqueIdentifier";
pub const kOfxImageUnPreMultiplied: &str = "OfxImageAlphaUnPremultiplied";
pub const kOfxMessageError: &str = "OfxMessageError";
pub const kOfxMessageLog: &str = "OfxMessageLog";
pub const kOfxMessageQuestion: &str = "OfxMessageQuestion";
pub const kOfxMessageWarning: &str = "OfxMessageWarning";
pub const kOfxParamCoordinatesCanonical: &str = "OfxParamCoordinatesCanonical";
pub const kOfxParamCoordinatesNormalised: &str = "OfxParamCoordinatesNormalised";
pub const kOfxParamDoubleTypePlain: &str = "OfxParamDoubleTypePlain";
pub const kOfxParamDoubleTypeX: &str = "OfxParamDoubleTypeX";
pub const kOfxParamDoubleTypeXAbsolute: &str = "OfxParamDoubleTypeXAbsolute";
pub const kOfxParamDoubleTypeXY: &str = "OfxParamDoubleTypeXY";
pub const kOfxParamDoubleTypeXYAbsolute: &str = "OfxParamDoubleTypeXYAbsolute";
pub const kOfxParamDoubleTypeY: &str = "OfxParamDoubleTypeY";
pub const kOfxParamDoubleTypeYAbsolute: &str = "OfxParamDoubleTypeYAbsolute";
pub const kOfxParamHostPropMaxPages: &str = "OfxParamHostPropMaxPages";
pub const kOfxParamHostPropMaxParameters: &str = "OfxParamHostPropMaxParameters";
pub const kOfxParamHostPropPageRowColumnCount: &str = "OfxParamHostPropPageRowColumnCount";
pub const kOfxParamHostPropSupportsBooleanAnimation: &str = "OfxParamHostPropSupportsBooleanAnimation";
pub const kOfxParamHostPropSupportsChoiceAnimation: &str = "OfxParamHostPropSupportsChoiceAnimation";
pub const kOfxParamHostPropSupportsCustomAnimation: &str = "OfxParamHostPropSupportsCustomAnimation";
pub const kOfxParamHostPropSupportsCustomInteract: &str = "OfxParamHostPropSupportsCustomInteract";
pub const kOfxParamHostPropSupportsParametricAnimation: &str = "OfxParamHostPropSupportsParametricAnimation";
pub const kOfxParamHostPropSupportsStrChoice: &str = "OfxParamHostPropSupportsStrChoice";
pub const kOfxParamHostPropSupportsStrChoiceAnimation: &str = "OfxParamHostPropSupportsStrChoiceAnimation";
pub const kOfxParamHostPropSupportsStringAnimation: &str = "OfxParamHostPropSupportsStringAnimation";
pub const kOfxParamInvalidateValueChange: &str = "OfxParamInvalidateValueChange";
pub const kOfxParamPropAnimates: &str = "OfxParamPropAnimates";
pub const kOfxParamPropCacheInvalidation: &str = "OfxParamPropCacheInvalidation";
pub const kOfxParamPropCanUndo: &str = "OfxParamPropCanUndo";
pub const kOfxParamPropChoiceEnum: &str = "OfxParamPropChoiceEnum";
pub const kOfxParamPropChoiceOption: &str = "OfxParamPropChoiceOption";
pub const kOfxParamPropCustomInterpCallbackV1: &str = "OfxParamPropCustomCallbackV1";
pub const kOfxParamPropDataPtr: &str = "OfxParamPropDataPtr";
pub const kOfxParamPropDefault: &str = "OfxParamPropDefault";
pub const kOfxParamPropDefaultCoordinateSystem: &str = "OfxParamPropDefaultCoordinateSystem";
pub const kOfxParamPropDigits: &str = "OfxParamPropDigits";
pub const kOfxParamPropDimensionLabel: &str = "OfxParamPropDimensionLabel";
pub const kOfxParamPropDisplayMax: &str = "OfxParamPropDisplayMax";
pub const kOfxParamPropDisplayMin: &str = "OfxParamPropDisplayMin";
pub const kOfxParamPropDoubleType: &str = "OfxParamPropDoubleType";
pub const kOfxParamPropEnabled: &str = "OfxParamPropEnabled";
pub const kOfxParamPropEvaluateOnChange: &str = "OfxParamPropEvaluateOnChange";
pub const kOfxParamPropGroupOpen: &str = "OfxParamPropGroupOpen";
pub const kOfxParamPropHint: &str = "OfxParamPropHint";
pub const kOfxParamPropIncrement: &str = "OfxParamPropIncrement";
pub const kOfxParamPropInteractMinimumSize: &str = "OfxParamPropInteractMinimumSize";
pub const kOfxParamPropInteractPreferedSize: &str = "OfxParamPropInteractPreferedSize";
pub const kOfxParamPropInteractSize: &str = "OfxParamPropInteractSize";
pub const kOfxParamPropInteractSizeAspect: &str = "OfxParamPropInteractSizeAspect";
pub const kOfxParamPropInteractV1: &str = "OfxParamPropInteractV1";
pub const kOfxParamPropIsAnimating: &str = "OfxParamPropIsAnimating";
pub const kOfxParamPropIsAutoKeying: &str = "OfxParamPropIsAutoKeying";
pub const kOfxParamPropMax: &str = "OfxParamPropMax";
pub const kOfxParamPropMin: &str = "OfxParamPropMin";
pub const kOfxParamPropPageChild: &str = "OfxParamPropPageChild";
pub const kOfxParamPropParametricDimension: &str = "OfxParamPropParametricDimension";
pub const kOfxParamPropParametricInteractBackground: &str = "OfxParamPropParametricInteractBackground";
pub const kOfxParamPropParametricRange: &str = "OfxParamPropParametricRange";
pub const kOfxParamPropParametricUIColour: &str = "OfxParamPropParametricUIColour";
pub const kOfxParamPropParent: &str = "OfxParamPropParent";
pub const kOfxParamPropPersistant: &str = "OfxParamPropPersistant";
pub const kOfxParamPropPluginMayWrite: &str = "OfxParamPropPluginMayWrite";
pub const kOfxParamPropScriptName: &str = "OfxParamPropScriptName";
pub const kOfxParamPropSecret: &str = "OfxParamPropSecret";
pub const kOfxParamPropShowTimeMarker: &str = "OfxParamPropShowTimeMarker";
pub const kOfxParamPropStringFilePathExists: &str = "OfxParamPropStringFilePathExists";
pub const kOfxParamPropStringMode: &str = "OfxParamPropStringMode";
pub const kOfxParamPropType: &str = "OfxParamPropType";
pub const kOfxParamStringIsDirectoryPath: &str = "OfxParamStringIsDirectoryPath";
pub const kOfxParamStringIsFilePath: &str = "OfxParamStringIsFilePath";
pub const kOfxParamStringIsLabel: &str = "OfxParamStringIsLabel";
pub const kOfxParamStringIsMultiLine: &str = "OfxParamStringIsMultiLine";
pub const kOfxParamStringIsSingleLine: &str = "OfxParamStringIsSingleLine";
pub const kOfxParamTypeBoolean: &str = "OfxParamTypeBoolean";
pub const kOfxParamTypeChoice: &str = "OfxParamTypeChoice";
pub const kOfxParamTypeCustom: &str = "OfxParamTypeCustom";
pub const kOfxParamTypeDouble: &str = "OfxParamTypeDouble";
pub const kOfxParamTypeDouble2D: &str = "OfxParamTypeDouble2D";
pub const kOfxParamTypeDouble3D: &str = "OfxParamTypeDouble3D";
pub const kOfxParamTypeGroup: &str = "OfxParamTypeGroup";
pub const kOfxParamTypeInteger: &str = "OfxParamTypeInteger";
pub const kOfxParamTypeInteger2D: &str = "OfxParamTypeInteger2D";
pub const kOfxParamTypeInteger3D: &str = "OfxParamTypeInteger3D";
pub const kOfxParamTypePage: &str = "OfxParamTypePage";
pub const kOfxParamTypeParametric: &str = "OfxParamTypeParametric";
pub const kOfxParamTypePushButton: &str = "OfxParamTypePushButton";
pub const kOfxParamTypeRGB: &str = "OfxParamTypeRGB";
pub const kOfxParamTypeRGBA: &str = "OfxParamTypeRGBA";
pub const kOfxParamTypeStrChoice: &str = "OfxParamTypeStrChoice";
pub const kOfxParamTypeString: &str = "OfxParamTypeString";
pub const kOfxPluginPropFilePath: &str = "OfxPluginPropFilePath";
pub const kOfxPropAPIVersion: &str = "OfxPropAPIVersion";
pub const kOfxPropChangeReason: &str = "OfxPropChangeReason";
pub const kOfxPropHostOSHandle: &str = "OfxPropHostOSHandle";
pub const kOfxPropIcon: &str = "OfxPropIcon";
pub const kOfxPropInstanceData: &str = "OfxPropInstanceData";
pub const kOfxPropIsInteractive: &str = "OfxPropIsInteractive";
pub const kOfxPropLabel: &str = "OfxPropLabel";
pub const kOfxPropLongLabel: &str = "OfxPropLongLabel";
pub const kOfxPropName: &str = "OfxPropName";
pub const kOfxPropPluginDescription: &str = "OfxPropPluginDescription";
pub const kOfxPropShortLabel: &str = "OfxPropShortLabel";
pub const kOfxPropTime: &str = "OfxPropTime";
pub const kOfxPropType: &str = "OfxPropType";
pub const kOfxPropVersion: &str = "OfxPropVersion";
pub const kOfxPropVersionLabel: &str = "OfxPropVersionLabel";
pub const kOfxTypeClip: &str = "OfxTypeClip";
pub const kOfxTypeImage: &str = "OfxTypeImage";
pub const kOfxTypeImageEffect: &str = "OfxTypeImageEffect";
pub const kOfxTypeImageEffectHost: &str = "OfxTypeImageEffectHost";
pub const kOfxTypeImageEffectInstance: &str = "OfxTypeImageEffectInstance";
pub const kOfxTypeParameter: &str = "OfxTypeParameter";
