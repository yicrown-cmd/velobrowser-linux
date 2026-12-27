// VeloBrowser - Linux (GTK / WebKitGTK) duzeltmeleri.
// Konum: src-tauri/src/linux.rs

use gtk::gdk::{self, ModifierType};
use gtk::glib::Propagation;
use gtk::prelude::*;
use tauri::{AppHandle, Manager, Webview};

use crate::{Shortcut, run_shortcut, set_zoom, topbar_h};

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

/// Odak web sayfasindayken de kisayollar calissin.
pub fn attach_shortcuts(app: &AppHandle, webview: &Webview) {
    let app = app.clone();
    let result = webview.with_webview(move |platform| {
        let view = platform.inner();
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
