use super::*;
use std::{cell::RefCell, mem::offset_of, ptr};

// The sys aliases all have the latest size. This allocation actually ends
// at EndFrameCapture, with 18 unused ABI slots between version and start.
#[repr(C)]
struct Api10 {
    version: sys::pRENDERDOC_GetAPIVersion,
    reserved: [Option<unsafe extern "C" fn()>; 18],
    start: sys::pRENDERDOC_StartFrameCapture,
    active: sys::pRENDERDOC_IsFrameCapturing,
    end: sys::pRENDERDOC_EndFrameCapture,
}

const API_10: Api10 = Api10 {
    version: Some(version),
    reserved: [None; 18],
    start: Some(start),
    active: Some(active),
    end: Some(end),
};

#[repr(C)]
struct Api14 {
    base: Api10,
    multi: sys::pRENDERDOC_TriggerMultiFrameCapture,
    comments: sys::pRENDERDOC_SetCaptureFileComments,
    discard: sys::pRENDERDOC_DiscardFrameCapture,
}

const _: () = {
    use sys::RENDERDOC_API_1_7_0 as Layout;
    assert!(offset_of!(Api10, start) == offset_of!(Layout, StartFrameCapture));
    assert!(size_of::<Api10>() == offset_of!(Layout, TriggerMultiFrameCapture));
    assert!(size_of::<Api14>() == offset_of!(Layout, ShowReplayUI));
};

#[derive(Debug, PartialEq)]
enum Event {
    Start(usize, usize),
    End(usize, usize),
    Discard(usize, usize),
}

thread_local! {
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn version(major: *mut i32, minor: *mut i32, patch: *mut i32) {
    unsafe {
        major.write(1);
        minor.write(0);
        patch.write(0);
    }
}

unsafe extern "C" fn start(device: *mut c_void, window: *mut c_void) {
    EVENTS.with_borrow_mut(|log| log.push(Event::Start(device.addr(), window.addr())));
}

unsafe extern "C" fn active() -> u32 {
    EVENTS.with_borrow(|log| matches!(log.last(), Some(Event::Start(..))) as u32)
}

unsafe extern "C" fn end(device: *mut c_void, window: *mut c_void) -> u32 {
    EVENTS.with_borrow_mut(|log| log.push(Event::End(device.addr(), window.addr())));
    1
}

unsafe extern "C" fn discard(device: *mut c_void, window: *mut c_void) -> u32 {
    EVENTS.with_borrow_mut(|log| log.push(Event::Discard(device.addr(), window.addr())));
    1
}

// SAFETY: The caller supplies a compatible prefix that stays alive until the
// connection and all its guards have been dropped.
unsafe fn mock<T>(table: &T, requested_version: Version) -> RenderDocInApp {
    EVENTS.with_borrow_mut(Vec::clear);
    RenderDocInApp {
        api: NonNull::from(table).cast(),
        _guard: None,
        requested_version,
        _not_sync: Cell::new(()),
    }
}

#[test]
fn truncated_1_0_table_rejects_every_extension_and_returns_armed_guard() {
    let table = API_10;
    let app = unsafe { mock(&table, V1_0) };
    assert_eq!(app.get_api_version().unwrap(), (1, 0, 0));
    assert!(!app.supports_annotations());
    assert!(!app.is_frame_capturing().unwrap());
    let guard = app
        .start_frame_capture_guard(
            Some(ptr::without_provenance_mut(11)),
            Some(ptr::without_provenance_mut(22)),
        )
        .unwrap();
    let (guard, err) = guard.discard().unwrap_err();
    assert!(matches!(
        err,
        InAppError::UnsupportedApiVersion {
            min: V1_4,
            got: V1_0,
            ..
        }
    ));
    assert!(app.is_frame_capturing().unwrap());
    assert!(guard.finish().unwrap());
    assert_eq!(EVENTS.take(), [Event::Start(11, 22), Event::End(11, 22)]);

    let object = crate::GlResourceReference::new(0x82E1, 7);
    for (result, expected) in [
        (app.trigger_multi_frame_capture(2), V1_1),
        (app.set_capture_file_comments(None, "test"), V1_2),
        (app.show_replay_ui().map(drop), V1_5),
        (app.set_capture_title("test"), V1_6),
        (app.set_object_annotation(None, object, "key", "test"), V1_7),
        // The version check must return before the runtime can see any pointer.
        (
            unsafe { app.set_command_annotation(None, ptr::null_mut(), "key", true) },
            V1_7,
        ),
    ] {
        assert!(
            matches!(result, Err(InAppError::UnsupportedApiVersion { min, got: V1_0, .. }) if min == expected)
        );
    }
}

#[test]
fn overlapping_guard_is_rejected_and_drop_ends_once() {
    let table = API_10;
    let app = unsafe { mock(&table, V1_0) };
    let guard = app
        .start_frame_capture_guard(None, Some(ptr::without_provenance_mut(25)))
        .unwrap();
    assert!(matches!(
        app.start_frame_capture_guard(None, None),
        Err(InAppError::CaptureAlreadyInProgress)
    ));
    drop(guard);
    assert!(!app.is_frame_capturing().unwrap());
    assert_eq!(EVENTS.take(), [Event::Start(0, 25), Event::End(0, 25)]);
}

#[test]
fn discard_1_4_uses_original_pair_without_saving() {
    let table = Api14 {
        base: API_10,
        multi: None,
        comments: None,
        discard: Some(discard),
    };
    let app = unsafe { mock(&table, V1_4) };
    let guard = app
        .start_frame_capture_guard(Some(ptr::without_provenance_mut(33)), None)
        .unwrap();
    assert!(guard.discard().unwrap());
    assert_eq!(EVENTS.take(), [Event::Start(33, 0), Event::Discard(33, 0)]);
}

#[test]
fn missing_discard_preserves_guard_and_drop_ignores_missing_end() {
    let table = Api14 {
        base: Api10 {
            end: None,
            ..API_10
        },
        multi: None,
        comments: None,
        discard: None,
    };
    let app = unsafe { mock(&table, V1_4) };
    let guard = app.start_frame_capture_guard(None, None).unwrap();
    let (guard, error) = guard.discard().unwrap_err();
    assert!(matches!(
        error,
        InAppError::MissingFunction("DiscardFrameCapture")
    ));
    drop(guard);
    assert_eq!(EVENTS.take(), [Event::Start(0, 0)]);
}

#[test]
fn connection_is_send() {
    fn check<T: Send>() {}
    check::<RenderDocInApp>();
}

#[cfg(windows)]
#[test]
fn windows_rejects_truncated_library_names() {
    assert!(matches!(
        RenderDocInApp::load("renderdoc.dll\0other"),
        Err(InAppError::InteriorNul)
    ));
}

#[test]
fn both_annotation_calls_pass_non_numeric_widths_through_ffi() {
    use sys::RENDERDOC_AnnotationType as Kind;
    unsafe extern "C" fn annotate(
        _: RENDERDOC_DevicePointer,
        target: *mut c_void,
        _: *const std::ffi::c_char,
        kind: Kind,
        width: u32,
        value: *const sys::RENDERDOC_AnnotationValue,
    ) -> u32 {
        if width != 0 || target.is_null() || value.is_null() {
            return 3;
        }
        match kind {
            Kind::eRENDERDOC_String if unsafe { CStr::from_ptr((*value).string) } == c"pass" => 0,
            Kind::eRENDERDOC_APIObject if unsafe { (*value).apiObject } == target => 0,
            _ => 3,
        }
    }
    let table = sys::RENDERDOC_API_1_7_0 {
        SetObjectAnnotation: Some(annotate),
        SetCommandAnnotation: Some(annotate),
        ..Default::default()
    };
    let app = unsafe { mock(&table, V1_7) };
    let mut handle = 0u32;
    let raw = ptr::from_mut(&mut handle).cast::<c_void>();
    let object = AnnotationTarget::from(raw);
    for value in [
        AnnotationValue::String("pass"),
        AnnotationValue::ApiObject(object),
    ] {
        app.set_object_annotation(None, object, "key", value)
            .unwrap();
        // SAFETY: The mock accepts the live handle as its queue.
        unsafe { app.set_command_annotation(None, raw, "key", value) }.unwrap();
    }
    assert!(matches!(
        app.set_object_annotation(None, object, "key", 42u32),
        Err(InAppError::InvalidAnnotationCall)
    ));
}

#[cfg(feature = "raw-window-handle")]
#[test]
fn window_helpers_pair_the_same_window_and_reject_wildcards_before_start() {
    use raw_window_handle::{WindowHandle, XlibWindowHandle};
    let table = Api14 {
        base: API_10,
        multi: None,
        comments: None,
        discard: Some(discard),
    };
    let app = unsafe { mock(&table, V1_4) };
    // SAFETY: These mock XIDs contain no borrowed pointers.
    let window = unsafe { WindowHandle::borrow_raw(XlibWindowHandle::new(13).into()) };
    let null = unsafe { WindowHandle::borrow_raw(XlibWindowHandle::new(0).into()) };
    assert!(matches!(
        app.start_frame_capture_window_guard(None, &null),
        Err(InAppError::WindowHandle(crate::WindowHandleError::Null))
    ));
    let guard = app.start_frame_capture_window_guard(None, &window).unwrap();
    assert!(guard.finish().unwrap());
    app.start_frame_capture_window(None, &window).unwrap();
    assert!(app.end_frame_capture_window(None, &window).unwrap());
    app.start_frame_capture_window(None, &window).unwrap();
    assert!(app.discard_frame_capture_window(None, &window).unwrap());
    assert_eq!(
        EVENTS.take(),
        [
            Event::Start(0, 13),
            Event::End(0, 13),
            Event::Start(0, 13),
            Event::End(0, 13),
            Event::Start(0, 13),
            Event::Discard(0, 13),
        ]
    );
}
