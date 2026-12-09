//! Forward `NSView` child queries to AccessKit while preserving the native editor selection.
use accesskit::TreeUpdate;
use accesskit_macos::Adapter;

use super::*;
use crate::app::accessibility::Handler;

struct Entry {
    adapter: Adapter,
    activation: Handler,
    chat_focus: bool,
}

thread_local! {
    static VIEWS: RefCell<HashMap<usize, Entry>> = RefCell::default();
}

pub(crate) struct ChatAccessibility {
    key: usize,
}

impl ChatAccessibility {
    pub(crate) fn new(window: &Window, handler: Handler) -> Option<Self> {
        let view = ns_view(window)?;
        let view = std::ptr::from_ref(view).cast_mut();
        let key = view as usize;
        // SAFETY: Winit owns this live NSView. Window construction is on the AppKit main thread.
        let adapter = unsafe { Adapter::new(view.cast(), window.has_focus(), handler.clone()) };
        VIEWS.with_borrow_mut(|views| {
            views.insert(
                key,
                Entry {
                    adapter,
                    activation: handler,
                    chat_focus: false,
                },
            );
        });
        Some(Self { key })
    }

    pub(crate) fn update(&mut self, chat_focus: bool, update: impl FnOnce() -> TreeUpdate) {
        let events = VIEWS.with_borrow_mut(|views| {
            let entry = views.get_mut(&self.key)?;
            entry.chat_focus = chat_focus;
            entry.adapter.update_if_active(update)
        });
        if let Some(events) = events {
            events.raise();
        }
    }

    pub(crate) fn focus_changed(&mut self, focused: bool) {
        let events = VIEWS.with_borrow_mut(|views| {
            views
                .get_mut(&self.key)?
                .adapter
                .update_view_focus_state(focused)
        });
        if let Some(events) = events {
            events.raise();
        }
    }
}

impl Drop for ChatAccessibility {
    fn drop(&mut self) {
        let _ = VIEWS.try_with(|views| views.borrow_mut().remove(&self.key));
    }
}

pub(super) fn attached(view: *mut AnyObject) -> bool {
    VIEWS.with_borrow(|views| views.contains_key(&(view as usize)))
}

pub(super) fn add_methods(class: &AnyClass) {
    let hit_types = CString::new(format!("@@:{}", CGPoint::ENCODING)).unwrap();
    type HitTest = extern "C-unwind" fn(*mut AnyObject, Sel, CGPoint) -> *mut AnyObject;
    // SAFETY: each function signature matches its AppKit selector and type encoding.
    // The methods are added only to the live content view class, without replacing any own method.
    unsafe {
        add_raw_method(
            class,
            sel!(accessibilityChildren),
            std::mem::transmute::<Object, Imp>(children),
            c"@@:",
        );
        add_raw_method(
            class,
            sel!(accessibilityFocusedUIElement),
            std::mem::transmute::<Object, Imp>(focused),
            c"@@:",
        );
        add_raw_method(
            class,
            sel!(accessibilityHitTest:),
            std::mem::transmute::<HitTest, Imp>(hit_test),
            &hit_types,
        );
    }
}

extern "C-unwind" fn children(this: *mut AnyObject, _cmd: Sel) -> *mut AnyObject {
    VIEWS.with_borrow_mut(|views| {
        views
            .get_mut(&(this as usize))
            .map_or(std::ptr::null_mut(), |entry| {
                entry.adapter.view_children(&mut entry.activation).cast()
            })
    })
}

extern "C-unwind" fn focused(this: *mut AnyObject, _cmd: Sel) -> *mut AnyObject {
    if SELECTIONS.with_borrow(|selections| selections.contains_key(&(this as usize))) {
        return this;
    }
    VIEWS.with_borrow_mut(|views| {
        let child: *mut AnyObject =
            views
                .get_mut(&(this as usize))
                .map_or(std::ptr::null_mut(), |entry| {
                    let focused = entry.adapter.focus(&mut entry.activation);
                    if entry.chat_focus {
                        focused.cast()
                    } else {
                        std::ptr::null_mut()
                    }
                });
        // The view is still the focused accessibility element for the code editor,
        // so services can query AXSelectedText and AXSelectedTextRange as before.
        if child.is_null() { this } else { child }
    })
}

extern "C-unwind" fn hit_test(this: *mut AnyObject, _cmd: Sel, at: CGPoint) -> *mut AnyObject {
    let point = accesskit_foundation::NSPoint::new(at.x, at.y);
    let child: *mut AnyObject = VIEWS.with_borrow_mut(|views| {
        views
            .get_mut(&(this as usize))
            .map_or(std::ptr::null_mut(), |entry| {
                entry.adapter.hit_test(point, &mut entry.activation).cast()
            })
    });
    if child.is_null() { this } else { child }
}
