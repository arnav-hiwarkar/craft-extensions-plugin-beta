use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSError, NSPoint, NSRect, NSSize, NSString};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore};
use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;
use wry::raw_window_handle::{AppKitWindowHandle, HandleError, HasWindowHandle, WindowHandle};
use wry::{WebView, WebViewExtMacOS};

pub(super) type Rules = Rc<RefCell<Option<Result<Retained<WKContentRuleList>, String>>>>;

pub(super) fn compile(mtm: MainThreadMarker, source: &str) -> Rules {
    let rules: Rules = Rc::default();
    #[allow(unsafe_code)]
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else {
        *rules.borrow_mut() = Some(Err("the content rule store is unavailable".into()));
        return rules;
    };
    let done = Rc::clone(&rules);
    let handler = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
        #[allow(unsafe_code)]
        let (list, error) = unsafe { (Retained::retain(list), error.as_ref()) };
        let result =
            list.ok_or_else(|| error.map_or_else(|| "the content rules did not compile".to_owned(), |e| e.localizedDescription().to_string()));
        *done.borrow_mut() = Some(result);
    });
    let (identifier, source) = (NSString::from_str("craft-web-blocked"), NSString::from_str(source));
    #[allow(unsafe_code)]
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(Some(&identifier), Some(&source), Some(&handler));
    }
    rules
}

pub(super) fn attach(webview: &WebView, rules: &WKContentRuleList) {
    let manager = webview.manager();
    #[allow(unsafe_code)]
    unsafe {
        manager.addContentRuleList(rules);
    }
}

pub(super) struct Window {
    window: Retained<NSWindow>,
    view: Retained<NSView>,
}

impl Window {
    pub(super) fn open(mtm: MainThreadMarker, title: &str, width: f64, height: f64) -> Option<Window> {
        let _ = NSApplication::sharedApplication(mtm);
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable | NSWindowStyleMask::Miniaturizable;
        let frame = NSRect::new(NSPoint::new(200.0, 200.0), NSSize::new(width, height));
        #[allow(unsafe_code)]
        let window = unsafe {
            let window =
                NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, style, NSBackingStoreType::Buffered, false);
            window.setReleasedWhenClosed(false);
            window
        };
        window.setTitle(&NSString::from_str(title));
        let view = window.contentView()?;
        window.makeKeyAndOrderFront(None);
        Some(Window { window, view })
    }
}

impl HasWindowHandle for Window {
    #[allow(unsafe_code)]
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = AppKitWindowHandle::new(NonNull::from(&*self.view).cast());
        Ok(unsafe { WindowHandle::borrow_raw(raw.into()) })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.window.close();
    }
}
