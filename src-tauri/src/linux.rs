// VeloBrowser - Linux (GTK / WebKitGTK) duzeltmeleri.
// Konum: src-tauri/src/linux.rs

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use gtk::gdk::{self, ModifierType};
use gtk::glib::Propagation;
use gtk::prelude::*;
use tauri::{AppHandle, Emitter, Manager, Webview};
use webkit2gtk::glib::translate::{ToGlibPtr, from_glib_full};
use webkit2gtk::{
    CacheModel, FindControllerExt, FindOptions, SettingsExt, UserContentManager,
    UserContentManagerExt, WebContextExt, WebViewExt, ffi,
};

use crate::{Shortcut, run_shortcut, set_zoom, topbar_h, with_browser};

const FILTER_ID: &str = "velo-adblock";

struct ContentFilter(*mut ffi::WebKitUserContentFilter);

impl Clone for ContentFilter {
    fn clone(&self) -> Self {
        unsafe { Self(ffi::webkit_user_content_filter_ref(self.0)) }
    }
}

impl Drop for ContentFilter {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ffi::webkit_user_content_filter_unref(self.0) };
        }
    }
}

thread_local! {
    static FILTER_STORE: RefCell<*mut ffi::WebKitUserContentFilterStore> =
        const { RefCell::new(std::ptr::null_mut()) };
    static FILTER: RefCell<Option<ContentFilter>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct FindState {
    current: u32,
    total: u32,
}

fn find_states() -> &'static Mutex<HashMap<u32, FindState>> {
    static STATES: OnceLock<Mutex<HashMap<u32, FindState>>> = OnceLock::new();
    STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn emit_find_count(app: &AppHandle, id: u32, current: u32, total: u32) {
    if with_browser(app, |b| b.active) != id {
        return;
    }
    let _ = app.emit_to("main", "find-count", (current, total));
}

fn set_find_state(app: &AppHandle, id: u32, update: impl FnOnce(&mut FindState)) {
    let (current, total) = {
        let mut map = find_states().lock().unwrap_or_else(|e| e.into_inner());
        let state = map.entry(id).or_default();
        update(state);
        (state.current, state.total)
    };
    emit_find_count(app, id, current, total);
}

fn tab_id_of(webview: &Webview) -> Option<u32> {
    webview.label().strip_prefix("tab-")?.parse::<u32>().ok()
}

/// GtkBox, webview'lara verilen konum ve boyutu yok sayar. Bu yuzden hepsi bir
/// GtkOverlay'e tasinir: arayuz altta tum pencereyi kaplar, sekmeler onun ustunde
/// ust cubugun altindan baslar (Windows'taki duzenin aynisi).
/// Yeni acilan sekme once kutuya eklendigi icin her cagrida tasinir.
pub fn layout(app: &AppHandle) {
    let Some(ui) = app.get_webview("main") else { return };
    let top = topbar_h() as i32;
    let result = ui.with_webview(move |platform| {
        let view: gtk::Widget = platform.inner().upcast();
        let Some(parent) = view.parent() else { return };
        let (vbox, overlay) = match parent.downcast::<gtk::Overlay>() {
            Ok(overlay) => {
                let Some(vbox) = overlay.parent().and_then(|w| w.downcast::<gtk::Box>().ok()) else {
                    return;
                };
                (vbox, overlay)
            }
            Err(parent) => {
                let Ok(vbox) = parent.downcast::<gtk::Box>() else {
                    eprintln!("linux yerlesim: GtkBox bulunamadi");
                    return;
                };
                let overlay = gtk::Overlay::new();
                vbox.remove(&view);
                overlay.add(&view);
                vbox.pack_start(&overlay, true, true, 0);
                overlay.show();
                (vbox, overlay)
            }
        };
        for child in vbox.children() {
            if child.is::<webkit2gtk::WebView>() {
                let visible = child.is_visible();
                vbox.remove(&child);
                overlay.add_overlay(&child);
                if visible {
                    child.grab_focus();
                }
            }
        }
        for child in overlay.children() {
            if child != view {
                child.set_margin_top(top);
            }
        }
    });
    if let Err(error) = result {
        eprintln!("linux yerlesim hatasi: {error}");
    }
}

fn zoom(app: &AppHandle, step: i32) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = set_zoom(app, step).await {
            eprintln!("yakinlastirma hatasi: {error}");
        }
    });
}

/// Sekmenin sesini acar veya kapatir.
pub fn set_muted(webview: &Webview, muted: bool) {
    let result = webview.with_webview(move |platform| {
        platform.inner().set_is_muted(muted);
    });
    if let Err(error) = result {
        eprintln!("linux ses kapatma hatasi: {error}");
    }
}

/// Sayfada arama (WebKitGTK FindController).
pub fn find_in_page(app: &AppHandle, webview: &Webview, action: String, term: String) {
    let Some(id) = tab_id_of(webview) else { return };
    let events = app.clone();
    let result = webview.with_webview(move |platform| {
        let Some(find) = platform.inner().find_controller() else {
            let _ = events.emit_to("main", "find-error", "FindController bulunamadi");
            return;
        };
        match action.as_str() {
            "next" => {
                find.search_next();
                set_find_state(&events, id, |s| {
                    if s.total > 0 {
                        s.current = if s.current >= s.total { 1 } else { s.current + 1 };
                    }
                });
            }
            "prev" => {
                find.search_previous();
                set_find_state(&events, id, |s| {
                    if s.total > 0 {
                        s.current = if s.current <= 1 { s.total } else { s.current - 1 };
                    }
                });
            }
            "start" => {
                find.search_finish();
                set_find_state(&events, id, |s| {
                    s.current = 0;
                    s.total = 0;
                });
                if term.is_empty() {
                    return;
                }
                let options = (FindOptions::CASE_INSENSITIVE | FindOptions::WRAP_AROUND).bits();
                find.count_matches(&term, options, 10_000);
                find.search(&term, options, 10_000);
            }
            _ => {
                find.search_finish();
                set_find_state(&events, id, |s| {
                    s.current = 0;
                    s.total = 0;
                });
            }
        }
    });
    if let Err(error) = result {
        eprintln!("linux arama hatasi: {error}");
    }
}

/// WebKit Content Blocker JSON kurallarini BLOCKED_HOSTS listesinden uretir.
fn content_blocker_json() -> String {
    let rules: Vec<serde_json::Value> = crate::BLOCKED_HOSTS
        .iter()
        .map(|host| {
            let escaped = host.replace('.', r"\.");
            serde_json::json!({
                "trigger": {
                    "url-filter": format!(r"^https?://([^/]+\.)?{escaped}([:/]|$)")
                },
                "action": {
                    "type": "block"
                }
            })
        })
        .collect();
    serde_json::to_string(&rules).unwrap_or_else(|_| "[]".to_string())
}

fn add_filter_to_manager(manager: &UserContentManager, filter: &ContentFilter) {
    let ptr: *mut ffi::WebKitUserContentManager = manager.to_glib_none().0;
    unsafe {
        ffi::webkit_user_content_manager_add_filter(ptr, filter.0);
    }
}

struct SaveContext {
    app: AppHandle,
    store: *mut ffi::WebKitUserContentFilterStore,
    manager: UserContentManager,
}

unsafe extern "C" fn on_filter_saved(
    _source_object: *mut webkit2gtk::glib::gobject_ffi::GObject,
    result: *mut webkit2gtk::gio::ffi::GAsyncResult,
    user_data: webkit2gtk::glib::ffi::gpointer,
) {
    let ctx = unsafe { Box::from_raw(user_data.cast::<SaveContext>()) };
    let mut error: *mut webkit2gtk::glib::ffi::GError = std::ptr::null_mut();
    let raw_filter =
        unsafe { ffi::webkit_user_content_filter_store_save_finish(ctx.store, result, &mut error) };
    if !error.is_null() {
        let err: webkit2gtk::glib::Error = unsafe { from_glib_full(error) };
        eprintln!("linux ag engelleyici derlenemedi: {err}");
        return;
    }
    if raw_filter.is_null() {
        return;
    }
    let filter = ContentFilter(raw_filter);
    if with_browser(&ctx.app, |b| !b.adblock_off) {
        add_filter_to_manager(&ctx.manager, &filter);
    }
    FILTER.with(|f| *f.borrow_mut() = Some(filter));
}

fn apply_filter(app: &AppHandle, webview: &Webview, enabled: bool) {
    let cache_dir = app
        .path()
        .app_local_data_dir()
        .ok()
        .map(|p| p.join("content-filters"));
    let filter_app = app.clone();
    let result = webview.with_webview(move |platform| {
        let Some(manager) = platform.inner().user_content_manager() else { return };
        if !enabled {
            UserContentManagerExt::remove_filter_by_id(&manager, FILTER_ID);
            return;
        }
        if let Some(filter) = FILTER.with(|f| f.borrow().clone()) {
            add_filter_to_manager(&manager, &filter);
            return;
        }
        let Some(cache_dir) = cache_dir else { return };
        let store_ptr = FILTER_STORE.with(|s| {
            let mut ptr = s.borrow_mut();
            if ptr.is_null() {
                let _ = std::fs::create_dir_all(&cache_dir);
                if let Ok(path_c) = CString::new(cache_dir.to_string_lossy().as_bytes()) {
                    *ptr = unsafe { ffi::webkit_user_content_filter_store_new(path_c.as_ptr()) };
                }
            }
            *ptr
        });
        if store_ptr.is_null() {
            return;
        }
        let Ok(id_c) = CString::new(FILTER_ID) else { return };
        let source = webkit2gtk::glib::Bytes::from_owned(content_blocker_json().into_bytes());
        let ctx = Box::into_raw(Box::new(SaveContext {
            app: filter_app,
            store: store_ptr,
            manager,
        }));
        unsafe {
            ffi::webkit_user_content_filter_store_save(
                store_ptr,
                id_c.as_ptr(),
                source.to_glib_none().0,
                std::ptr::null_mut(),
                Some(on_filter_saved),
                ctx.cast(),
            );
        }
    });
    if let Err(error) = result {
        eprintln!("linux ag engelleyici kurulamadi: {error}");
    }
}

/// Acik tum sekmelerde ag seviyesinde engelleyiciyi acar/kapatir.
pub fn set_adblock(app: &AppHandle, enabled: bool) {
    let Some(window) = app.get_window("main") else { return };
    for webview in window.webviews() {
        if webview.label().starts_with("tab-") {
            apply_filter(app, &webview, enabled);
        }
    }
}

/// Odak web sayfasindayken de kisayollar calissin; sekme icin arama, video,
/// RAM ve ag seviyesinde engelleyici ayarlari baglansin.
pub fn attach_shortcuts(app: &AppHandle, webview: &Webview) {
    let tab_id = tab_id_of(webview);
    if tab_id.is_some() {
        let enabled = with_browser(app, |b| !b.adblock_off);
        apply_filter(app, webview, enabled);
    }

    let app = app.clone();
    let result = webview.with_webview(move |platform| {
        let view = platform.inner();

        // Video (MSE / MediaCapabilities) ve RAM kullanim ayarlari.
        if tab_id.is_some() {
            if let Some(settings) = WebViewExt::settings(&view) {
                settings.set_enable_media(true);
                settings.set_enable_mediasource(true);
                settings.set_enable_media_capabilities(true);
                settings.set_enable_media_stream(true);
                settings.set_enable_webaudio(true);
                settings.set_enable_encrypted_media(true);
                settings.set_media_playback_requires_user_gesture(false);
            }
            if let Some(context) = WebViewExt::context(&view) {
                context.set_cache_model(CacheModel::DocumentBrowser);
            }
        }

        // Sayfada arama sonuc sayaci sinyalleri.
        if let Some(id) = tab_id
            && let Some(find) = view.find_controller()
        {
            let a = app.clone();
            find.connect_counted_matches(move |_, match_count| {
                set_find_state(&a, id, |s| {
                    s.total = match_count;
                    if match_count == 0 {
                        s.current = 0;
                    } else if s.current == 0 || s.current > match_count {
                        s.current = 1;
                    }
                });
            });
            let a = app.clone();
            find.connect_found_text(move |_, _| {
                set_find_state(&a, id, |s| {
                    if s.current == 0 {
                        s.current = 1;
                    }
                });
            });
            let a = app.clone();
            find.connect_failed_to_find_text(move |_| {
                set_find_state(&a, id, |s| {
                    s.current = 0;
                    s.total = 0;
                });
            });
        }

        // Ctrl + fare tekerlegi ile yakinlastirma.
        let scroll_app = app.clone();
        view.connect_scroll_event(move |_, event| {
            if !event.state().contains(ModifierType::CONTROL_MASK) {
                return Propagation::Proceed;
            }
            let step = match event.direction() {
                gdk::ScrollDirection::Up => 1,
                gdk::ScrollDirection::Down => -1,
                gdk::ScrollDirection::Smooth if event.delta().1 < 0.0 => 1,
                gdk::ScrollDirection::Smooth if event.delta().1 > 0.0 => -1,
                _ => return Propagation::Stop,
            };
            zoom(&scroll_app, step);
            Propagation::Stop
        });
        view.connect_key_press_event(move |_, event| {
            let state = event.state();
            // Alt veya AltGr basiliyken karisma.
            if state.intersects(ModifierType::MOD1_MASK | ModifierType::MOD5_MASK) {
                return Propagation::Proceed;
            }
            let ctrl = state.contains(ModifierType::CONTROL_MASK);
            let shift = state.contains(ModifierType::SHIFT_MASK);
            let pressed = event.keyval();
            let key = if pressed == gdk::keys::constants::Tab
                || pressed == gdk::keys::constants::ISO_Left_Tab
            {
                0x09
            } else if pressed == gdk::keys::constants::F5 {
                0x74
            } else {
                pressed
                    .to_unicode()
                    .map_or(0, |c| u32::from(c.to_ascii_uppercase()))
            };
            if ctrl {
                let step = match pressed.to_unicode() {
                    Some('+' | '=') => Some(1),
                    Some('-') => Some(-1),
                    Some('0') => Some(0),
                    _ => None,
                };
                if let Some(step) = step {
                    zoom(&app, step);
                    return Propagation::Stop;
                }
            }
            match Shortcut::from_key(key, ctrl, shift) {
                Some(shortcut) => {
                    run_shortcut(&app, shortcut);
                    Propagation::Stop
                }
                None => Propagation::Proceed,
            }
        });
    });
    if let Err(error) = result {
        eprintln!("linux kisayol kancasi kurulamadi: {error}");
    }
}
