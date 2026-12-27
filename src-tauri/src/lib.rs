use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
mod linux;

use serde::{Deserialize, Serialize};
#[cfg(windows)]
use webview2_com::{
    AcceleratorKeyPressedEventHandler, CallDevToolsProtocolMethodCompletedHandler, FaviconChangedEventHandler,
    FindActiveMatchIndexChangedEventHandler, FindMatchCountChangedEventHandler,
    FindStartCompletedHandler, WebResourceRequestedEventHandler, ZoomFactorChangedEventHandler,
    take_pwstr,
};
#[cfg(windows)]
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2_2, ICoreWebView2_8, ICoreWebView2_15, ICoreWebView2_19,
    ICoreWebView2_28, ICoreWebView2Environment15, ICoreWebView2Find,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
};
#[cfg(windows)]
use windows::core::{HSTRING, Interface, PWSTR};
#[cfg(windows)]
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_PHYSICAL_KEY_STATUS,
};
#[cfg(windows)]
use windows::core::w;
#[cfg(windows)]
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use tauri_plugin_updater::UpdaterExt;
use tauri::webview::{
    DownloadEvent, NewWindowFeatures, NewWindowResponse, PageLoadEvent, WebviewBuilder, WebviewWindowBuilder,
};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Rect, Url, Webview, WebviewUrl,
    WebviewWindow, Window, WindowEvent,
};

// --- Ayarlar -----------------------------------------------------------------

// style.css icindeki --topbar-h degerleriyle ayni olmali
static MARKS_BAR: AtomicBool = AtomicBool::new(false);
fn topbar_h() -> f64 {
    if MARKS_BAR.load(Ordering::Relaxed) { 97.0 } else { 67.0 }
}
const SLEEP_AFTER_SECS: u64 = 3 * 60;
const MINIMIZED_SLEEP_AFTER_SECS: u64 = 5 * 60;
const TICK: Duration = Duration::from_secs(2);
const SHORTCUT_DEBOUNCE: Duration = Duration::from_millis(80);

const BLOCKED_HOSTS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "google-analytics.com",
    "googletagmanager.com",
    "googletagservices.com",
    "adservice.google.com",
    "amazon-adsystem.com",
    "adnxs.com",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "scorecardresearch.com",
    "hotjar.com",
    "connect.facebook.net",
    "ads-twitter.com",
    "mc.yandex.ru",
    "clarity.ms",
    "mixpanel.com",
    "api.segment.io",
    "quantserve.com",
    "rubiconproject.com",
    "pubmatic.com",
];

// --- Windows Tema Rengi (Accent Color) ---------------------------------------

#[cfg(windows)]
fn read_windows_accent() -> Option<String> {
    // Kayit defteri dogrudan okunur; her turda reg.exe baslatilmaz.
    let mut abgr = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\DWM"),
            w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut abgr as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if !status.is_ok() {
        return None;
    }
    let [r, g, b, _] = abgr.to_le_bytes();
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

#[cfg(not(windows))]
fn read_windows_accent() -> Option<String> {
    None
}

fn sync_accent(app: &AppHandle, force: bool) {
    let Some(color) = read_windows_accent() else { return };
    let changed = with_browser(app, |b| {
        if force || b.accent != color {
            b.accent = color.clone();
            true
        } else {
            false
        }
    });
    if changed {
        let _ = app.emit_to("main", "accent-changed", color);
    }
}

fn profile_dir(app: &AppHandle) -> Option<PathBuf> {
    let base = app.path().app_local_data_dir().ok()?;
    let dir = base.join("WebViewProfile");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

// --- Sayfaya enjekte edilen engelleyici ve kisayol koprusu ------------------

const BLOCKER_JS: &str = r#"
(() => {
  if (window.__velo) return;
  const HOSTS = __HOSTS__;
  const SELECTOR = [
    'ins.adsbygoogle', '[id^="google_ads_iframe"]', '[id^="div-gpt-ad"]', '[data-ad-slot]',
    '.ad-banner', '.ad-container', '.ad-slot', '[id^="taboola-"]', '.OUTBRAIN', '.advertisement', '#tads', '#bottomads',
    'ytd-rich-item-renderer:has(ytd-ad-slot-renderer)', 'ytd-ad-slot-renderer', 'ytd-in-feed-ad-layout-renderer', '#player-ads', '#masthead-ad',
    'ytd-engagement-panel-section-list-renderer[target-id="engagement-panel-ads"]'
  ].join(',');
  let enabled = __ENABLED__;
  let count = 0;
  let dirty = false;
  let timer = 0;
  const seen = new WeakSet();

  const isBlocked = (u) => {
    if (!enabled || !u) return false;
    try {
      const h = new URL(String(u), location.href).hostname;
      return HOSTS.some((d) => h === d || h.endsWith('.' + d));
    } catch { return false; }
  };
  const fail = (el) => { count++; setTimeout(() => el.dispatchEvent(new Event('error')), 0); };

  const realFetch = window.fetch;
  window.fetch = function (input, init) {
    const url = input instanceof Request ? input.url : input;
    if (isBlocked(url)) { count++; return Promise.reject(new TypeError('VeloBrowser: engellendi')); }
    return realFetch.call(this, input, init);
  };

  const blockedXhr = new WeakSet();
  const realOpen = XMLHttpRequest.prototype.open;
  const realSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function (method, url, ...rest) {
    if (isBlocked(url)) blockedXhr.add(this); else blockedXhr.delete(this);
    return realOpen.call(this, method, url, ...rest);
  };
  XMLHttpRequest.prototype.send = function (body) {
    if (!blockedXhr.has(this)) return realSend.call(this, body);
    fail(this);
    setTimeout(() => this.dispatchEvent(new Event('loadend')), 0);
  };

  if (navigator.sendBeacon) {
    const realBeacon = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = (url, data) => {
      if (isBlocked(url)) { count++; return true; }
      return realBeacon(url, data);
    };
  }

  for (const proto of [HTMLScriptElement.prototype, HTMLImageElement.prototype, HTMLIFrameElement.prototype]) {
    const desc = Object.getOwnPropertyDescriptor(proto, 'src');
    Object.defineProperty(proto, 'src', {
      configurable: true,
      enumerable: true,
      get: desc.get,
      set(value) {
        if (isBlocked(value)) fail(this); else desc.set.call(this, value);
      },
    });
  }

  // --- YouTube video reklamlari ---
  if (/(^|\.)youtube\.com$/.test(location.hostname)) {
    const KEYS = ['adPlacements', 'playerAds', 'adSlots'];
    // Ana sayfa / arama / yan liste reklamlari: listedeki ogeyi komple cikar.
    const isAd = (x) => !!x && typeof x === 'object' &&
      !!(x.adSlotRenderer || x.richItemRenderer?.content?.adSlotRenderer);
    const strip = (node) => {
      if (!node || typeof node !== 'object') return;
      if (Array.isArray(node)) {
        for (let i = node.length - 1; i >= 0; i--) {
          if (isAd(node[i])) { node.splice(i, 1); count++; } else strip(node[i]);
        }
        return;
      }
      for (const k in node) strip(node[k]);
    };

    const prune = (o) => {
      if (!enabled || !o || typeof o !== 'object') return o;
      strip(o);
      for (const t of [o, o.playerResponse]) {
        if (!t) continue;
        for (const k of KEYS) {
          if (k in t) { delete t[k]; count++; }
        }
      }
      return o;
    };

    const realParse = JSON.parse;
    JSON.parse = function (...args) { return prune(realParse.apply(this, args)); };
    const realJson = Response.prototype.json;
    Response.prototype.json = function () { return realJson.call(this).then(prune); };

    let initial;
    Object.defineProperty(window, 'ytInitialPlayerResponse', {
      configurable: true,
      get: () => initial,
      set: (v) => { initial = prune(v); },
    });

    let initialData;
    Object.defineProperty(window, 'ytInitialData', {
      configurable: true,
      get: () => initialData,
      set: (v) => { initialData = prune(v); },
    });

    // Yedek: yine de reklam baslarsa sonuna sar.
    setInterval(() => {
      if (!enabled) return;
      const player = document.querySelector('.html5-video-player.ad-showing');
      if (!player) return;
      const video = player.querySelector('video');
      if (video && Number.isFinite(video.duration)) video.currentTime = video.duration;
      player.querySelector('.ytp-skip-ad-button, .ytp-ad-skip-button-modern')?.click();
    }, 300);

    // --- YouTube ses seviyesi kaliciligi ---
    const VOL_KEY = '__velo_yt_volume';
    const readVol = () => {
      try {
        const raw = localStorage.getItem(VOL_KEY);
        if (!raw) return null;
        const parsed = realParse(raw);
        if (!parsed || typeof parsed.volume !== 'number') return null;
        return {
          volume: Math.min(1, Math.max(0, parsed.volume)),
          muted: !!parsed.muted,
        };
      } catch { return null; }
    };
    const writeYtStorage = (state) => {
      try {
        const now = Date.now();
        const payload = JSON.stringify({
          data: JSON.stringify({ volume: Math.round(state.volume * 100), muted: !!state.muted }),
          expiration: now + 30 * 24 * 60 * 60 * 1000,
          creation: now,
        });
        localStorage.setItem('yt-player-volume', payload);
        sessionStorage.setItem('yt-player-volume', payload);
      } catch {}
    };
    const saveVol = (volume, muted) => {
      const state = {
        volume: Math.min(1, Math.max(0, volume)),
        muted: !!muted,
      };
      savedVol = state;
      try { localStorage.setItem(VOL_KEY, JSON.stringify(state)); } catch {}
      writeYtStorage(state);
    };

    let savedVol = readVol();
    let userVolAction = 0;
    let ignoreVolEvent = false;
    if (savedVol) writeYtStorage(savedVol);

    const markVolAction = () => { userVolAction = Date.now(); };
    window.addEventListener('pointerdown', (e) => {
      if (e.target instanceof Element && e.target.closest('.ytp-volume-area, .ytp-volume-panel, .ytp-volume-slider, .ytp-mute-button')) {
        markVolAction();
      }
    }, true);
    window.addEventListener('wheel', (e) => {
      if (e.target instanceof Element && e.target.closest('.ytp-volume-area, .ytp-volume-panel, .html5-video-player')) {
        markVolAction();
      }
    }, true);
    window.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowUp' || e.key === 'ArrowDown' || e.key === 'm' || e.key === 'M') {
        markVolAction();
      }
    }, true);

    const isRecentUserVolAction = () => Date.now() - userVolAction < 1500;

    const applySavedVol = (video) => {
      if (!savedVol) return;
      const player = document.querySelector('.html5-video-player');
      if (player?.classList.contains('ad-showing')) return;
      ignoreVolEvent = true;
      try {
        if (player) {
          const pct = Math.round(savedVol.volume * 100);
          if (typeof player.setVolume === 'function') player.setVolume(pct);
          if (savedVol.muted && typeof player.mute === 'function') player.mute();
          else if (!savedVol.muted && typeof player.unMute === 'function') player.unMute();
        }
        if (video) {
          if (Math.abs(video.volume - savedVol.volume) > 0.01) video.volume = savedVol.volume;
          if (video.muted !== savedVol.muted) video.muted = savedVol.muted;
        }
      } finally {
        setTimeout(() => { ignoreVolEvent = false; }, 0);
      }
    };

    const bindVideoVol = (video) => {
      if (video.__veloVolBound) return;
      video.__veloVolBound = true;
      applySavedVol(video);
      video.addEventListener('volumechange', () => {
        if (ignoreVolEvent) return;
        if (document.querySelector('.html5-video-player.ad-showing')) return;
        if (isRecentUserVolAction() || !savedVol) {
          saveVol(video.volume, video.muted);
        } else {
          applySavedVol(video);
        }
      });
    };

    const watchVideos = () => {
      for (const v of document.querySelectorAll('video')) bindVideoVol(v);
    };
    let volObsTimer = 0;
    const scheduleWatchVideos = () => {
      if (!volObsTimer) {
        volObsTimer = setTimeout(() => { volObsTimer = 0; watchVideos(); }, 300);
      }
    };
    document.addEventListener('DOMContentLoaded', watchVideos);
    new MutationObserver(scheduleWatchVideos).observe(document, { childList: true, subtree: true });
    let volTries = 0;
    const volTimer = setInterval(() => {
      const v = document.querySelector('video');
      if (v) {
        bindVideoVol(v);
        if (savedVol && !isRecentUserVolAction() && (Math.abs(v.volume - savedVol.volume) > 0.01 || v.muted !== savedVol.muted)) {
          applySavedVol(v);
        }
      }
      if (++volTries > 30) clearInterval(volTimer);
    }, 200);
  }

  const sheet = new CSSStyleSheet();
  sheet.replaceSync(SELECTOR + '{display:none !important}');
  // Ince, oksuz kaydirma cubugu.
  const scrollSheet = new CSSStyleSheet();
  scrollSheet.replaceSync(
    'html{scrollbar-width:auto !important;scrollbar-color:auto !important}' +
    'html::-webkit-scrollbar{width:8px;height:8px;background:transparent}' +
    'html::-webkit-scrollbar-button{display:none}' +
    'html::-webkit-scrollbar-thumb{background:#8a8a8a;border:2px solid transparent;background-clip:content-box;border-radius:4px}'
  );
  const sweep = () => {
    timer = 0;
    if (!document.adoptedStyleSheets.includes(scrollSheet)) {
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, scrollSheet];
    }
    sheet.disabled = !enabled;
    if (!document.adoptedStyleSheets.includes(sheet)) {
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    }
    if (!enabled) return;
    for (const el of document.querySelectorAll(SELECTOR)) {
      if (!seen.has(el)) { seen.add(el); count++; }
    }
    for (const el of document.querySelectorAll('script[src],img[src],iframe[src]')) {
      if (!seen.has(el) && isBlocked(el.getAttribute('src'))) { seen.add(el); el.remove(); count++; }
    }
  };
  const schedule = () => { if (!timer) timer = setTimeout(sweep, 250); };
  new MutationObserver(schedule).observe(document, { childList: true, subtree: true });
  document.addEventListener('DOMContentLoaded', sweep);
  document.addEventListener('input', () => { dirty = true; }, true);
  document.addEventListener('submit', () => { dirty = false; }, true);

  Object.defineProperty(window, '__velo', {
    value: Object.freeze({
      setEnabled(on) { enabled = on; sweep(); },
      favicon() {
        const icon = document.querySelector(
          'link[rel~="icon"][href], link[rel="shortcut icon"][href], link[rel="apple-touch-icon"][href]'
        );
        if (icon) {
          try { return new URL(icon.getAttribute('href'), location.href).href; } catch {}
        }
        return /^https?:$/.test(location.protocol) ? location.origin + '/favicon.ico' : '';
      },
      status() {
        const playing = [...document.querySelectorAll('video,audio')].some((m) => !m.paused && !m.ended);
        const m = [...document.querySelectorAll('video,audio')]
          .find((x) => x.currentTime > 0 && !x.ended && Number.isFinite(x.duration));
        const meta = navigator.mediaSession?.metadata;
        const media = m ? {
          title: String(meta?.title || document.title), artist: String(meta?.artist || location.hostname),
          playing: !m.paused, pos: Math.floor(m.currentTime), dur: Math.floor(m.duration),
        } : null;
        return { blocked: count, busy: playing || dirty, media };
      },
    }),
  });
})();
"#;

fn blocker_script(enabled: bool) -> String {
    let hosts = serde_json::to_string(BLOCKED_HOSTS).expect("host listesi");
    BLOCKER_JS
        .replace("__HOSTS__", &hosts)
        .replace("__ENABLED__", if enabled { "true" } else { "false" })
}

fn is_blocked(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        BLOCKED_HOSTS.iter().any(|d| {
            host == *d || host.strip_suffix(d).is_some_and(|rest| rest.ends_with('.'))
        })
    })
}

// --- Ag seviyesinde engelleme -----------------------------------------------

static NET_BLOCKED: AtomicBool = AtomicBool::new(false);

/// Engelli adrese giden istek agda durdurulur (HTML'e yazili script/img dahil).
#[cfg(windows)]
unsafe fn block_requests(app: &AppHandle, core: &ICoreWebView2) -> windows::core::Result<()> {
    let app = app.clone();
    let handler = WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
        let (Some(sender), Some(args)) = (sender, args) else { return Ok(()) };
        unsafe {
            let mut uri = PWSTR::null();
            args.Request()?.Uri(&mut uri)?;
            let uri = take_pwstr(uri);
            if !Url::parse(&uri).is_ok_and(|u| is_blocked(&u)) {
                return Ok(());
            }
            let blocked = with_browser(&app, |b| {
                if !b.adblock_off {
                    b.blocked += 1;
                }
                !b.adblock_off
            });
            if blocked {
                let response = sender
                    .cast::<ICoreWebView2_2>()?
                    .Environment()?
                    .CreateWebResourceResponse(None, 403, w!("Blocked"), w!(""))?;
                args.SetResponse(&response)?;
                NET_BLOCKED.store(true, Ordering::Relaxed);
            }
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe {
        core.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        core.add_WebResourceRequested(&handler, &mut token)
    }
}

#[cfg(windows)]
fn attach_blocker(app: &AppHandle, platform: &tauri::webview::PlatformWebview) {
    let result = unsafe {
        platform
            .controller()
            .CoreWebView2()
            .and_then(|core| block_requests(app, &core))
    };
    if let Err(error) = result {
        eprintln!("engelleyici kurulamadi: {error}");
    }
}

// --- Durum (tek dogruluk kaynagi Rust tarafi) --------------------------------

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Media {
    title: String,
    artist: String,
    playing: bool,
    pos: f64,
    dur: f64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Tab {
    private: bool,
    muted: bool,
    zoom: f64,
    media: Option<Media>,
    id: u32,
    title: String,
    url: String,
    favicon: String,
    sleeping: bool,
    #[serde(skip)]
    last_active: Instant,
    #[serde(skip)]
    busy: bool,
    #[serde(skip)]
    page_blocked: u64,
}

#[derive(Default)]
struct Browser {
    tabs: Vec<Tab>,
    active: u32,
    next_id: u32,
    adblock_off: bool,
    blocked: u64,
    revision: u64,
    accent: String,
    closed: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    revision: u64,
    tabs: Vec<Tab>,
    active_id: u32,
    adblock: bool,
    blocked: u64,
    accent: String,
}

#[derive(Default)]
struct Shared {
    browser: Mutex<Browser>,
    ops: Mutex<()>,
    saved_session: Mutex<String>,
    last_shortcut: Mutex<Option<(Shortcut, Instant)>>,
    minimized_at: Mutex<Option<Instant>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn with_browser<T>(app: &AppHandle, f: impl FnOnce(&mut Browser) -> T) -> T {
    f(&mut lock(&app.state::<Shared>().browser))
}

fn with_tab(app: &AppHandle, id: u32, f: impl FnOnce(&mut Tab)) {
    with_browser(app, |b| {
        if let Some(tab) = b.tabs.iter_mut().find(|t| t.id == id) {
            f(tab);
        }
    });
}

fn snapshot(app: &AppHandle) -> Snapshot {
    with_browser(app, |b| {
        b.revision += 1;
        Snapshot {
            revision: b.revision,
            tabs: b.tabs.clone(),
            active_id: b.active,
            adblock: !b.adblock_off,
            blocked: b.blocked,
            accent: if b.accent.is_empty() {
                "#4b56a7".to_string()
            } else {
                b.accent.clone()
            },
        }
    })
}

// --- Oturum ------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct SavedTab {
    url: String,
    title: String,
}

#[derive(Serialize, Deserialize)]
struct Session {
    tabs: Vec<SavedTab>,
    active: usize,
}

fn session_path(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_local_data_dir().ok()?.join("session.json"))
}

fn save_session(app: &AppHandle) {
    let state = app.state::<Shared>();
    // Kilit yazma boyunca tutulur; eski durum yenisinin uzerine yazilamaz.
    let mut saved = lock(&state.saved_session);
    let session = with_browser(app, |b| Session {
        active: b.tabs.iter().filter(|t| !t.private).position(|t| t.id == b.active).unwrap_or(0),
        tabs: b
            .tabs
            .iter()
            .filter(|t| !t.private)
            .map(|t| SavedTab { url: t.url.clone(), title: t.title.clone() })
            .collect(),
    });
    if session.tabs.is_empty() {
        return;
    }
    let Ok(json) = serde_json::to_string(&session) else { return };
    if *saved == json {
        return;
    }
    let Some(path) = session_path(app) else { return };
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, &json).and_then(|_| std::fs::rename(&tmp, &path)).is_ok() {
        *saved = json;
    }
}

/// Sekmeler uyur halde yuklenir; yalnizca etkin olan WebView acar.
/// `ops` kilidi altinda cagrilmali.
fn restore_session(app: &AppHandle) -> bool {
    let Some(session) = session_path(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|j| serde_json::from_str::<Session>(&j).ok())
    else {
        return false;
    };
    let active = with_browser(app, |b| {
        for tab in session.tabs {
            b.next_id += 1;
            b.tabs.push(Tab {
                id: b.next_id,
                private: false,
                muted: false,
                zoom: 1.0,
                media: None,
                sleeping: !tab.url.is_empty(),
                title: tab.title,
                url: tab.url,
                favicon: String::new(),
                last_active: Instant::now(),
                busy: false,
                page_blocked: 0,
            });
        }
        b.tabs.get(session.active).or_else(|| b.tabs.first()).map(|t| t.id)
    });
    active.is_some_and(|id| activate(app, id).is_ok())
}

fn publish(app: &AppHandle) {
    save_session(app);
    let _ = app.emit_to("main", "state-changed", snapshot(app));
}

fn focus_ui_address(app: &AppHandle) {
    focus_main(app);
    let _ = app.emit_to("main", "focus-address", ());
}

fn focus_main(app: &AppHandle) {
    if let Some(window) = app.get_window("main") {
        let _ = window.set_focus();
    }
    if let Some(ui) = app.get_webview("main") {
        let _ = ui.set_focus();
    }
}

// --- Favicon ve sayfada arama ------------------------------------------------

#[cfg(windows)]
fn emit_find_count(app: &AppHandle, id: u32, find: &ICoreWebView2Find) {
    if with_browser(app, |b| b.active) != id {
        return;
    }
    let (mut current, mut total) = (0i32, 0i32);
    unsafe {
        let _ = find.ActiveMatchIndex(&mut current);
        let _ = find.MatchCount(&mut total);
    }
    let _ = app.emit_to("main", "find-count", (current.max(0), total.max(0)));
}

/// Eski WebView2 surumlerinde ilgili arayuz yoksa o ozellik atlanir.
#[cfg(windows)]
unsafe fn watch_page(app: &AppHandle, id: u32, core: &ICoreWebView2) {
    let mut token = 0i64;
    unsafe {
        if let Ok(core15) = core.cast::<ICoreWebView2_15>() {
            let app = app.clone();
            let handler = FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                let Some(sender) = sender else { return Ok(()) };
                let mut uri = PWSTR::null();
                sender.cast::<ICoreWebView2_15>()?.FaviconUri(&mut uri)?;
                let uri = take_pwstr(uri);
                with_tab(&app, id, |tab| tab.favicon = uri);
                publish(&app);
                Ok(())
            }));
            let _ = core15.add_FaviconChanged(&handler, &mut token);
        }
        if let Ok(find) = core.cast::<ICoreWebView2_28>().and_then(|c| c.Find()) {
            let a = app.clone();
            let count = FindMatchCountChangedEventHandler::create(Box::new(move |find, _| {
                if let Some(find) = find {
                    emit_find_count(&a, id, &find);
                }
                Ok(())
            }));
            let _ = find.add_MatchCountChanged(&count, &mut token);
            let a = app.clone();
            let index = FindActiveMatchIndexChangedEventHandler::create(Box::new(move |find, _| {
                if let Some(find) = find {
                    emit_find_count(&a, id, &find);
                }
                Ok(())
            }));
            let _ = find.add_ActiveMatchIndexChanged(&index, &mut token);
        }
    }
}

#[cfg(windows)]
unsafe fn run_find(core: &ICoreWebView2, action: &str, term: &str) -> windows::core::Result<()> {
    unsafe {
        let find = core.cast::<ICoreWebView2_28>()?.Find()?;
        match action {
            "next" => find.FindNext(),
            "prev" => find.FindPrevious(),
            "start" => {
                find.Stop()?;
                if term.is_empty() {
                    return Ok(());
                }
                let options = core
                    .cast::<ICoreWebView2_2>()?
                    .Environment()?
                    .cast::<ICoreWebView2Environment15>()?
                    .CreateFindOptions()?;
                options.SetFindTerm(&HSTRING::from(term))?;
                options.SetSuppressDefaultFindDialog(true)?;
                options.SetShouldHighlightAllMatches(true)?;
                let done = FindStartCompletedHandler::create(Box::new(|result| result));
                find.Start(&options, &done)
            }
            _ => find.Stop(),
        }
    }
}

#[tauri::command]
async fn find_in_page(app: AppHandle, action: String, term: String) -> Result<(), String> {
    let webview = active_webview(&app)?;
    let stop = action == "stop";
    #[cfg(windows)]
    {
        let target = webview.clone();
        let events = app.clone();
        target
            .with_webview(move |platform| {
                let result = unsafe {
                    platform
                        .controller()
                        .CoreWebView2()
                        .and_then(|core| run_find(&core, &action, &term))
                };
                if let Err(error) = result {
                    let _ = events.emit_to("main", "find-error", error.to_string());
                }
            })
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "linux")]
        linux::find_in_page(&app, &webview, action, term);
        #[cfg(not(target_os = "linux"))]
        let _ = (term, &action);
    }
    if stop {
        let _ = webview.set_focus();
    }
    Ok(())
}

// --- Kisayollar (tek kaynak) -------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Shortcut {
    NewTab,
    CloseTab,
    FocusAddressBar,
    ReopenTab,
    NextTab,
    PrevTab,
    Reload,
    Bookmark,
    Find,
    History,
    Downloads,
    NewPrivate,
}

impl Shortcut {
    fn from_key(key: u32, ctrl: bool, shift: bool) -> Option<Self> {
        const TAB: u32 = 0x09;
        const F5: u32 = 0x74;
        const T: u32 = b'T' as u32;
        const W: u32 = b'W' as u32;
        const L: u32 = b'L' as u32;
        const F: u32 = b'F' as u32;
        const D: u32 = b'D' as u32;
        const R: u32 = b'R' as u32;
        const H: u32 = b'H' as u32;
        const J: u32 = b'J' as u32;
        const N: u32 = b'N' as u32;
        match (ctrl, shift, key) {
            (true, false, T) => Some(Self::NewTab),
            (true, false, W) => Some(Self::CloseTab),
            (true, false, L) => Some(Self::FocusAddressBar),
            (true, true, T) => Some(Self::ReopenTab),
            (true, false, TAB) => Some(Self::NextTab),
            (true, true, TAB) => Some(Self::PrevTab),
            (true, false, R) | (false, false, F5) => Some(Self::Reload),
            (true, false, F) => Some(Self::Find),
            (true, false, D) => Some(Self::Bookmark),
            (true, false, H) => Some(Self::History),
            (true, false, J) => Some(Self::Downloads),
            (true, true, N) => Some(Self::NewPrivate),
            _ => None,
        }
    }
}

fn reopen_tab(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    let Some(url) = with_browser(app, |b| b.closed.pop()) else { return Ok(()) };
    let url = Url::parse(&url).map_err(|e| e.to_string())?;
    let result = open_tab(app, Some(url));
    publish(app);
    result
}

fn cycle_tab(app: &AppHandle, forward: bool) -> Result<(), String> {
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    let next = with_browser(app, |b| {
        let len = b.tabs.len();
        let index = b.tabs.iter().position(|t| t.id == b.active)?;
        let step = if forward { 1 } else { len - 1 };
        Some(b.tabs[(index + step) % len].id)
    });
    let Some(id) = next else { return Ok(()) };
    let result = activate(app, id);
    publish(app);
    result
}

/// Hem WebView2 kancasi hem de main.ts yedegi buradan gecer.
fn run_shortcut(app: &AppHandle, shortcut: Shortcut) {
    {
        let state = app.state::<Shared>();
        let mut last = lock(&state.last_shortcut);
        if last.is_some_and(|(s, at)| s == shortcut && at.elapsed() < SHORTCUT_DEBOUNCE) {
            return;
        }
        *last = Some((shortcut, Instant::now()));
    }
    let app = app.clone();
    // WebView2 geri cagrisi icinde WebView acmak/kapatmak kilitlenmeye yol acar.
    tauri::async_runtime::spawn(async move {
        let result = match shortcut {
            Shortcut::NewTab => new_tab(app).await,
            Shortcut::CloseTab => {
                let active = with_browser(&app, |b| b.active);
                close_tab(app, active).await
            }
            Shortcut::FocusAddressBar => {
                focus_ui_address(&app);
                Ok(())
            }
            Shortcut::ReopenTab => reopen_tab(&app),
            Shortcut::Bookmark => app
                .emit_to("main", "bookmark-toggle", ())
                .map_err(|e| e.to_string()),
            Shortcut::History => {
                focus_main(&app);
                app.emit_to("main", "history-open", ()).map_err(|e| e.to_string())
            }
            Shortcut::Downloads => {
                focus_main(&app);
                app.emit_to("main", "downloads-open", ()).map_err(|e| e.to_string())
            }
            Shortcut::NewPrivate => tab_action(app.clone(), 0, "private".into()).await,
            Shortcut::NextTab => cycle_tab(&app, true),
            Shortcut::PrevTab => cycle_tab(&app, false),
            Shortcut::Find => {
                if active_webview(&app).is_ok() {
                    focus_main(&app);
                    app.emit_to("main", "find-open", ()).map_err(|e| e.to_string())
                } else {
                    Ok(())
                }
            }
            Shortcut::Reload => match active_webview(&app) {
                Ok(webview) => webview.reload().map_err(|e| e.to_string()),
                Err(_) => Ok(()),
            },
        };
        if let Err(error) = result {
            eprintln!("kisayol hatasi: {error}");
        }
    });
}

#[cfg(windows)]
fn key_down(key: u16) -> bool {
    // En yuksek bit set ise tus basili.
    unsafe { GetKeyState(i32::from(key)) < 0 }
}

/// Sayfa JS'inden bagimsiz olarak Ctrl+T/W/L tuslarini WebView2 duzeyinde yakalar.
#[cfg(windows)]
fn attach_shortcuts(app: &AppHandle, webview: &Webview) {
    let app = app.clone();
    let tab_id = webview.label().strip_prefix("tab-").and_then(|s| s.parse::<u32>().ok());
    let result = webview.with_webview(move |platform| {
        if let Some(id) = tab_id
            && let Ok(core) = unsafe { platform.controller().CoreWebView2() }
        {
            unsafe { watch_page(&app, id, &core) };
            attach_blocker(&app, &platform);
            let events = app.clone();
            let handler = ZoomFactorChangedEventHandler::create(Box::new(move |sender, _| {
                let Some(sender) = sender else { return Ok(()) };
                let mut zoom = 1.0f64;
                unsafe { sender.ZoomFactor(&mut zoom)? };
                with_tab(&events, id, |t| t.zoom = zoom);
                publish(&events);
                Ok(())
            }));
            let mut token = 0i64;
            let _ = unsafe { platform.controller().add_ZoomFactorChanged(&handler, &mut token) };
        }
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            unsafe {
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                // AltGr = Ctrl+Alt oldugu icin Alt basiliyken karisma.
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || key_down(VK_MENU.0) {
                    return Ok(());
                }
                let mut key = 0u32;
                args.VirtualKey(&mut key)?;
                let Some(shortcut) =
                    Shortcut::from_key(key, key_down(VK_CONTROL.0), key_down(VK_SHIFT.0))
                else {
                    return Ok(());
                };
                args.SetHandled(true)?;

                let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                args.PhysicalKeyStatus(&mut status)?;
                if !status.WasKeyDown.as_bool() {
                    run_shortcut(&app, shortcut);
                }
            }
            Ok(())
        }));
        let mut token = 0i64;
        if let Err(error) =
            unsafe { platform.controller().add_AcceleratorKeyPressed(&handler, &mut token) }
        {
            eprintln!("kisayol kancasi kurulamadi: {error}");
        }
    });
    if let Err(error) = result {
        eprintln!("with_webview hatasi: {error}");
    }
}

#[cfg(not(windows))]
fn attach_shortcuts(app: &AppHandle, webview: &Webview) {
    #[cfg(target_os = "linux")]
    linux::attach_shortcuts(app, webview);
}

// --- Popup pencereleri (giris/odeme) -----------------------------------------

static POPUP_NO: AtomicU32 = AtomicU32::new(0);

/// Basliga sayfanin verdigi ad degil, gercek adresi yazilir (taklit edilemesin).
fn popup_title(url: &Url) -> String {
    let host = url.host_str().unwrap_or("bilinmeyen adres");
    let warn = if url.scheme() == "https" { "" } else { "GUVENLI DEGIL - " };
    format!("{warn}{host} - Velo")
}

fn popup_window(
    app: &AppHandle,
    url: &Url,
    features: NewWindowFeatures,
) -> tauri::Result<WebviewWindow> {
    let id = POPUP_NO.fetch_add(1, Ordering::Relaxed);
    let adblock = with_browser(app, |b| !b.adblock_off);
    let blank = Url::parse("about:blank").expect("about:blank");

    let mut builder =
        WebviewWindowBuilder::new(app, format!("popup-{id}"), WebviewUrl::External(blank))
            .title(popup_title(url))
            .inner_size(500.0, 650.0)
            .window_features(features)
            .initialization_script(blocker_script(adblock))
            .on_page_load(|window, payload| {
                let _ = window.set_title(&popup_title(payload.url()));
            });
    if let Some(dir) = profile_dir(app) {
        builder = builder.data_directory(dir);
    }
    let window = builder.build()?;
    #[cfg(windows)]
    {
        let events = app.clone();
        window.with_webview(move |platform| attach_blocker(&events, &platform))?;
    }
    Ok(window)
}

// Indirme surerken sekmeler uyutulmaz; uyutmak indirmeyi kesebilir.
static DOWNLOADS: AtomicU32 = AtomicU32::new(0);

#[tauri::command]
async fn open_downloads(app: AppHandle) -> Result<(), String> {
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    std::process::Command::new("explorer").arg(dir).spawn().map_err(|e| e.to_string())?;
    #[cfg(not(windows))]
    tauri_plugin_opener::open_path(dir, None::<&str>).map_err(|e| e.to_string())?;
    Ok(())
}

// --- WebView yonetimi --------------------------------------------------------

fn label(id: u32) -> String {
    format!("tab-{id}")
}

fn main_window(app: &AppHandle) -> Result<Window, String> {
    app.get_window("main").ok_or_else(|| "main penceresi yok".into())
}

// Sagdaki indirme paneli icin web sayfasindan ayrilan genislik.
static SIDE: AtomicU32 = AtomicU32::new(0);

#[tauri::command]
async fn set_side_panel(app: AppHandle, width: u32) -> Result<(), String> {
    SIDE.store(width.min(500), Ordering::Relaxed);
    layout(&main_window(&app)?);
    Ok(())
}

fn content_bounds(window: &Window) -> tauri::Result<Rect> {
    let size: LogicalSize<f64> = window.inner_size()?.to_logical(window.scale_factor()?);
    Ok(Rect {
        position: LogicalPosition::new(0.0, topbar_h()).into(),
        size: LogicalSize::new(
            (size.width - f64::from(SIDE.load(Ordering::Relaxed))).max(1.0),
            (size.height - topbar_h()).max(1.0),
        )
        .into(),
    })
}

fn layout(window: &Window) {
    #[cfg(target_os = "linux")]
    linux::layout(window.app_handle());
    let Ok(bounds) = content_bounds(window) else { return };
    for webview in window.webviews() {
        if webview.label().starts_with("tab-") {
            let _ = webview.set_bounds(bounds);
        }
    }
}

fn create_webview(app: &AppHandle, id: u32, url: Url) -> Result<(), String> {
    let window = main_window(app)?;
    let bounds = content_bounds(&window).map_err(|e| e.to_string())?;
    let adblock = with_browser(app, |b| !b.adblock_off);

    let nav_app = app.clone();
    let load_app = app.clone();
    let title_app = app.clone();
    let popup_app = app.clone();
    let download_app = app.clone();
    let (private, zoom, muted) = with_browser(app, |b| {
        b.tabs.iter().find(|t| t.id == id).map_or((false, 1.0, false), |t| (t.private, t.zoom, t.muted))
    });

    let mut builder = WebviewBuilder::new(label(id), WebviewUrl::External(url))
        .initialization_script(blocker_script(adblock))
        // Linux'ta yakinlastirma linux.rs icinde.
        .zoom_hotkeys_enabled(cfg!(windows))
        .incognito(private)
        .on_download(move |_, event| {
            match event {
                DownloadEvent::Requested { url, destination } => {
                    DOWNLOADS.fetch_add(1, Ordering::Relaxed);
                    if !private {
                        let name = destination.file_name().map(|n| n.to_string_lossy().into_owned());
                        let _ = download_app.emit_to("main", "download", (url.to_string(), name, "started", None::<u64>));
                    }
                }
                DownloadEvent::Finished { url, path, success } => {
                    let _ = DOWNLOADS.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
                    if !private {
                        let state = if success { "done" } else { "failed" };
                        let size = path.and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len());
                        let _ = download_app.emit_to("main", "download", (url.to_string(), None::<String>, state, size));
                    }
                }
                _ => {}
            }
            true
        })
        .on_navigation(move |url| {
            let block = with_browser(&nav_app, |b| {
                let block = !b.adblock_off && is_blocked(url);
                if block {
                    b.blocked += 1;
                }
                block
            });
            if block {
                publish(&nav_app);
            }
            !block
        })
        .on_page_load(move |webview: Webview, payload| {
            let url = payload.url().to_string();
            let started = matches!(payload.event(), PageLoadEvent::Started);
            with_tab(&load_app, id, |tab| {
                tab.url = url.clone();
                if started {
                    tab.page_blocked = 0;
                    tab.busy = false;
                    tab.favicon.clear();
                }
            });
            let on = with_browser(&load_app, |b| !b.adblock_off);
            let _ = webview.eval(format!("window.__velo?.setEnabled({on})"));
            #[cfg(not(windows))]
            if !started && url.starts_with("http") {
                let fav_app = load_app.clone();
                let _ = webview.eval_with_callback(
                    "window.__velo ? window.__velo.favicon() : ''",
                    move |json| {
                        if let Ok(serde_json::Value::String(fav)) = serde_json::from_str::<serde_json::Value>(&json)
                            && !fav.is_empty()
                        {
                            let changed = with_browser(&fav_app, |b| {
                                let Some(tab) = b.tabs.iter_mut().find(|t| t.id == id) else {
                                    return false;
                                };
                                if tab.favicon == fav {
                                    return false;
                                }
                                tab.favicon = fav;
                                true
                            });
                            if changed {
                                publish(&fav_app);
                            }
                        }
                    },
                );
            }
            publish(&load_app);
        })
        .on_document_title_changed(move |_, title| {
            with_tab(&title_app, id, |tab| tab.title = title);
            publish(&title_app);
        })
        .on_new_window(move |url, features| {
            // Boyut isteyen window.open = giris/odeme popup'i: window.opener korunsun.
            if !private
                && features.size().is_some()
                && matches!(url.scheme(), "http" | "https" | "about")
                && !(is_blocked(&url) && with_browser(&popup_app, |b| !b.adblock_off))
            {
                // Acilamazsa adressiz pencereye dusmek yerine reddedilir.
                return match popup_window(&popup_app, &url, features) {
                    Ok(window) => NewWindowResponse::Create { window },
                    Err(error) => {
                        eprintln!("popup acilamadi: {error}");
                        NewWindowResponse::Deny
                    }
                };
            }
            if matches!(url.scheme(), "http" | "https") {
                let app = popup_app.clone();
                tauri::async_runtime::spawn(async move {
                    let blocked = with_browser(&app, |b| {
                        let blocked = !b.adblock_off && is_blocked(&url);
                        if blocked {
                            b.blocked += 1;
                        }
                        blocked
                    });
                    if !blocked {
                        let state = app.state::<Shared>();
                        let _ops = lock(&state.ops);
                        let _ = open_tab_as(&app, Some(url), private);
                    }
                    publish(&app);
                });
            }
            NewWindowResponse::Deny
        });

    if let Some(dir) = profile_dir(app) {
        builder = builder.data_directory(dir);
    }

    let webview = window
        .add_child(builder, bounds.position, bounds.size)
        .map_err(|e| e.to_string())?;
    attach_shortcuts(app, &webview);
    if (zoom - 1.0).abs() > 0.001 {
        let _ = webview.set_zoom(zoom);
    }
    if muted {
        set_muted(&webview, true);
    }
    Ok(())
}

/// Sekmeyi etkinlestirir, uyuyorsa uyandirir. `ops` kilidi altinda cagrilmali.
fn activate(app: &AppHandle, id: u32) -> Result<(), String> {
    let wake = with_browser(app, |b| {
        let previous = b.active;
        if let Some(tab) = b.tabs.iter_mut().find(|t| t.id == previous) {
            tab.last_active = Instant::now();
        }
        let tab = b.tabs.iter().find(|t| t.id == id)?;
        let wake = tab.sleeping.then(|| tab.url.clone());
        b.active = id;
        Some(wake)
    })
    .ok_or("sekme bulunamadi")?;

    if let Some(url) = wake {
        let url = Url::parse(&url).map_err(|e| e.to_string())?;
        create_webview(app, id, url)?;
        with_tab(app, id, |tab| tab.sleeping = false);
    }

    for webview in main_window(app)?.webviews() {
        if webview.label() == label(id) {
            let _ = webview.show();
            let _ = webview.set_focus();
        } else if webview.label().starts_with("tab-") {
            let _ = webview.hide();
        }
    }
    if app.get_webview(&label(id)).is_none() {
        if let Some(ui) = app.get_webview("main") {
            let _ = ui.set_focus();
        }
    }
    #[cfg(target_os = "linux")]
    linux::layout(app);
    Ok(())
}

fn title_for(url: &Url) -> String {
    url.host_str().unwrap_or("Sekme").to_string()
}

/// `url` yoksa yerel yeni sekme sayfasi acilir (WebView yok, ag istegi yok).
/// `ops` kilidi altinda cagrilmali.
fn open_tab(app: &AppHandle, url: Option<Url>) -> Result<(), String> {
    open_tab_as(app, url, false)
}

fn open_tab_as(app: &AppHandle, url: Option<Url>, private: bool) -> Result<(), String> {
    let id = with_browser(app, |b| {
        b.next_id += 1;
        b.next_id
    });
    let empty = if private { "Gizli sekme" } else { "Yeni sekme" };
    with_browser(app, |b| {
        b.tabs.push(Tab {
            id,
            private,
            muted: false,
            zoom: 1.0,
            media: None,
            title: url.as_ref().map_or_else(|| empty.to_string(), title_for),
            url: url.as_ref().map(Url::to_string).unwrap_or_default(),
            sleeping: false,
            favicon: String::new(),
            last_active: Instant::now(),
            busy: false,
            page_blocked: 0,
        })
    });
    if let Some(url) = url
        && let Err(error) = create_webview(app, id, url)
    {
        with_browser(app, |b| b.tabs.retain(|t| t.id != id));
        return Err(error);
    }
    activate(app, id)
}

fn is_local(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

fn search_url(engine: &str, query: &str) -> Result<Url, String> {
    let (base, key) = match engine {
        "google" => ("https://www.google.com/search", "q"),
        "duckduckgo" => ("https://duckduckgo.com/", "q"),
        "startpage" => ("https://www.startpage.com/sp/search", "query"),
        _ => ("https://search.brave.com/search", "q"),
    };
    Url::parse_with_params(base, &[(key, query)]).map_err(|e| e.to_string())
}

fn parse_input(input: &str, engine: &str) -> Result<Url, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("adres bos".into());
    }
    if text.contains("://") {
        let mut url = Url::parse(text).map_err(|e| e.to_string())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("yalnizca http/https desteklenir".into());
        }
        if url.scheme() == "http" && !is_local(&url) {
            url.set_scheme("https").map_err(|_| "adres yukseltilemedi")?;
        }
        return Ok(url);
    }
    if !text.contains(char::is_whitespace) && (text.contains('.') || text.starts_with("localhost")) {
        if let Ok(mut url) = Url::parse(&format!("https://{text}")) {
            if is_local(&url) {
                let _ = url.set_scheme("http");
            }
            return Ok(url);
        }
    }
    search_url(engine, text)
}

fn active_webview(app: &AppHandle) -> Result<Webview, String> {
    let id = with_browser(app, |b| b.active);
    app.get_webview(&label(id)).ok_or_else(|| "etkin sekme yok".into())
}

// --- Varsayilan tarayici -----------------------------------------------------

/// Baska programdan gelen baglanti (komut satiri).
fn link_arg(args: impl IntoIterator<Item = String>) -> Option<Url> {
    args.into_iter()
        .skip(1)
        .filter_map(|a| Url::parse(&a).ok())
        .find(|u| matches!(u.scheme(), "http" | "https"))
}

/// Velo'yu Windows'un tarayici listesine ekler. Secimi kullanici yapar.
#[cfg(all(not(debug_assertions), windows))]
fn register_browser() {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = format!("\"{}\"", exe.display());
    let open = format!("{exe} \"%1\"");
    const APP: &str = r"HKCU\Software\Clients\StartMenuInternet\Velo";
    const CLASS: &str = r"HKCU\Software\Classes\VeloURL";
    let caps = format!(r"{APP}\Capabilities");
    let urls = format!(r"{caps}\URLAssociations");
    let entries = [
        (APP.to_string(), None, "Velo"),
        (format!(r"{APP}\shell\open\command"), None, exe.as_str()),
        (caps.clone(), Some("ApplicationName"), "Velo"),
        (caps.clone(), Some("ApplicationDescription"), "Velo Browser"),
        (urls.clone(), Some("http"), "VeloURL"),
        (urls, Some("https"), "VeloURL"),
        (CLASS.to_string(), None, "Velo URL"),
        (CLASS.to_string(), Some("URL Protocol"), ""),
        (format!(r"{CLASS}\shell\open\command"), None, open.as_str()),
        (
            r"HKCU\Software\RegisteredApplications".to_string(),
            Some("Velo"),
            r"Software\Clients\StartMenuInternet\Velo\Capabilities",
        ),
    ];
    for (key, name, value) in entries {
        let mut cmd = std::process::Command::new("reg");
        cmd.args(["add", &key]);
        match name {
            Some(n) => cmd.args(["/v", n]),
            None => cmd.arg("/ve"),
        };
        // 0x08000000: konsol penceresi acilmasin.
        let _ = cmd.args(["/d", value, "/f"]).creation_flags(0x0800_0000).status();
    }
}

#[cfg(all(not(debug_assertions), not(windows)))]
fn register_browser() {}

// --- Komutlar ----------------------------------------------------------------

#[tauri::command]
async fn init(app: AppHandle) -> Result<Snapshot, String> {
    sync_accent(&app, true);
    {
        let state = app.state::<Shared>();
        let _ops = lock(&state.ops);
        if with_browser(&app, |b| b.tabs.is_empty()) && !restore_session(&app) {
            open_tab(&app, None)?;
        }
        if let Some(url) = link_arg(std::env::args()) {
            open_tab(&app, Some(url))?;
        }
    }
    Ok(snapshot(&app))
}

#[tauri::command]
async fn new_tab(app: AppHandle) -> Result<(), String> {
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    let result = open_tab(&app, None);
    publish(&app);
    result
}

#[tauri::command]
async fn switch_tab(app: AppHandle, id: u32) -> Result<(), String> {
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    let result = activate(&app, id);
    publish(&app);
    result
}

#[tauri::command]
async fn close_tab(app: AppHandle, id: u32) -> Result<(), String> {
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);

    if let Some(webview) = app.get_webview(&label(id)) {
        webview.close().map_err(|e| e.to_string())?;
    }
    let next = with_browser(&app, |b| {
        let index = b.tabs.iter().position(|t| t.id == id)?;
        let removed = b.tabs.remove(index);
        if !removed.url.is_empty() && !removed.private {
            b.closed.push(removed.url);
            if b.closed.len() > 20 {
                b.closed.remove(0);
            }
        }
        if b.active != id {
            return None;
        }
        Some(b.tabs.get(index).or_else(|| b.tabs.last()).map(|t| t.id))
    });
    let result = match next {
        Some(Some(next_id)) => activate(&app, next_id),
        Some(None) => open_tab(&app, None),
        None => Ok(()),
    };
    publish(&app);
    result
}

/// main.ts yedegi.
#[tauri::command]
async fn shortcut(app: AppHandle, action: String) -> Result<(), String> {
    let shortcut = match action.as_str() {
        "new_tab" => Shortcut::NewTab,
        "close_tab" => Shortcut::CloseTab,
        "focus_address" => Shortcut::FocusAddressBar,
        "reopen_tab" => Shortcut::ReopenTab,
        "next_tab" => Shortcut::NextTab,
        "prev_tab" => Shortcut::PrevTab,
        "reload" => Shortcut::Reload,
        "bookmark" => Shortcut::Bookmark,
        "find" => Shortcut::Find,
        "history" => Shortcut::History,
        "downloads" => Shortcut::Downloads,
        "new_private" => Shortcut::NewPrivate,
        _ => return Err("bilinmeyen kisayol".into()),
    };
    run_shortcut(&app, shortcut);
    Ok(())
}

#[tauri::command]
async fn navigate(app: AppHandle, input: String, engine: String) -> Result<(), String> {
    let url = parse_input(&input, &engine)?;
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    let id = with_browser(&app, |b| b.active);
    if let Some(webview) = app.get_webview(&label(id)) {
        return webview.navigate(url).map_err(|e| e.to_string());
    }
    create_webview(&app, id, url.clone())?;
    with_tab(&app, id, |tab| {
        tab.title = title_for(&url);
        tab.url = url.to_string();
    });
    let result = activate(&app, id);
    publish(&app);
    result
}

#[tauri::command]
async fn history_action(app: AppHandle, action: String) -> Result<(), String> {
    let webview = active_webview(&app)?;
    match action.as_str() {
        "back" => webview.eval("history.back()"),
        "forward" => webview.eval("history.forward()"),
        "reload" => webview.reload(),
        _ => return Err("bilinmeyen islem".into()),
    }
    .map_err(|e| e.to_string())
}

/// Cerezler, onbellek ve kapatilan sekmeler silinir. Sekmeler ayni profili paylasir.
#[tauri::command]
async fn clear_data(app: AppHandle) -> Result<(), String> {
    let webview = main_window(&app)?
        .webviews()
        .into_iter()
        .find(|w| {
            with_browser(&app, |b| b.tabs.iter().any(|t| !t.private && label(t.id) == w.label()))
        })
        .ok_or("once bir site ac")?;
    webview.clear_all_browsing_data().map_err(|e| e.to_string())?;
    with_browser(&app, |b| b.closed.clear());
    Ok(())
}

#[tauri::command]
async fn set_adblock(app: AppHandle, enabled: bool) -> Result<(), String> {
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    with_browser(&app, |b| b.adblock_off = !enabled);
    #[cfg(target_os = "linux")]
    linux::set_adblock(&app, enabled);
    if let Ok(webview) = active_webview(&app) {
        let _ = webview.reload();
    }
    for webview in main_window(&app)?.webviews() {
        if webview.label().starts_with("tab-") {
            let _ = webview.eval(format!("window.__velo?.setEnabled({enabled})"));
        }
    }
    publish(&app);
    Ok(())
}

#[cfg(windows)]
fn set_muted(webview: &Webview, muted: bool) {
    let _ = webview.with_webview(move |platform| {
        let result = unsafe {
            platform
                .controller()
                .CoreWebView2()
                .and_then(|c| c.cast::<ICoreWebView2_8>())
                .and_then(|c| c.SetIsMuted(muted))
        };
        if let Err(error) = result {
            eprintln!("ses kapatilamadi: {error}");
        }
    });
}

#[cfg(not(windows))]
fn set_muted(webview: &Webview, muted: bool) {
    #[cfg(target_os = "linux")]
    linux::set_muted(webview, muted);
    #[cfg(not(target_os = "linux"))]
    let _ = (webview, muted);
}

#[tauri::command]
async fn move_tab(app: AppHandle, id: u32, target: u32) -> Result<(), String> {
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    with_browser(&app, |b| {
        let from = b.tabs.iter().position(|t| t.id == id);
        let to = b.tabs.iter().position(|t| t.id == target);
        if let (Some(from), Some(to)) = (from, to) {
            let tab = b.tabs.remove(from);
            b.tabs.insert(to, tab);
        }
    });
    publish(&app);
    Ok(())
}

#[tauri::command]
async fn tab_action(app: AppHandle, id: u32, action: String) -> Result<(), String> {
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    let tab = with_browser(&app, |b| b.tabs.iter().find(|t| t.id == id).cloned());
    let result = match (action.as_str(), tab) {
        ("private", _) => open_tab_as(&app, None, true),
        ("duplicate", Some(tab)) => open_tab_as(&app, Url::parse(&tab.url).ok(), tab.private),
        ("reload", _) => match app.get_webview(&label(id)) {
            Some(webview) => webview.reload().map_err(|e| e.to_string()),
            None => Ok(()),
        },
        ("mute", Some(tab)) => {
            with_tab(&app, id, |t| t.muted = !tab.muted);
            if let Some(webview) = app.get_webview(&label(id)) {
                set_muted(&webview, !tab.muted);
            }
            Ok(())
        }
        _ => Ok(()),
    };
    publish(&app);
    result
}

#[tauri::command]
async fn media_action(app: AppHandle, id: u32, action: String) -> Result<(), String> {
    let step = match action.as_str() {
        "back" => "m.currentTime -= 10",
        "forward" => "m.currentTime += 10",
        _ => "m.paused ? m.play() : m.pause()",
    };
    let Some(webview) = app.get_webview(&label(id)) else { return Ok(()) };
    webview
        .eval(format!(
            "(() => {{ const m = [...document.querySelectorAll('video,audio')].find((x) => x.currentTime > 0 && !x.ended); if (m) {step}; }})()"
        ))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_zoom(app: AppHandle, step: i32) -> Result<(), String> {
    let webview = active_webview(&app)?;
    let id = with_browser(&app, |b| b.active);
    let current = with_browser(&app, |b| b.tabs.iter().find(|t| t.id == id).map_or(1.0, |t| t.zoom));
    let zoom = if step == 0 { 1.0 } else { (current + f64::from(step.signum()) * 0.1).clamp(0.3, 3.0) };
    webview.set_zoom(zoom).map_err(|e| e.to_string())?;
    with_tab(&app, id, |t| t.zoom = zoom);
    publish(&app);
    Ok(())
}

// --- Arka plan dongusu: URL/sayac takibi, sekme uyutma ve tema rengi --------

fn apply_status(app: &AppHandle, id: u32, json: &str) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let (Some(count), Some(busy)) = (value["blocked"].as_u64(), value["busy"].as_bool()) else {
        return;
    };
    let count = count.min(100_000);
    let media: Option<Media> = serde_json::from_value(value["media"].clone()).unwrap_or(None);
    let changed = with_browser(app, |b| {
        let Some(tab) = b.tabs.iter_mut().find(|t| t.id == id) else { return false };
        tab.busy = busy;
        let media_changed = tab.media != media;
        tab.media = media;
        let delta = count.checked_sub(tab.page_blocked).unwrap_or(count);
        tab.page_blocked = count;
        b.blocked += delta;
        delta > 0 || media_changed
    });
    if changed {
        publish(app);
    }
}

fn tick(app: &AppHandle) {
    sync_accent(app, false);

    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    let limit = Duration::from_secs(SLEEP_AFTER_SECS);
    let minimized_sleep = lock(&state.minimized_at)
        .is_some_and(|at| at.elapsed() >= Duration::from_secs(MINIMIZED_SLEEP_AFTER_SECS));
    let (tabs, active) = with_browser(app, |b| (b.tabs.clone(), b.active));
    let mut changed = NET_BLOCKED.swap(false, Ordering::Relaxed);

    for tab in tabs.iter().filter(|t| !t.sleeping) {
        let Some(webview) = app.get_webview(&label(tab.id)) else { continue };

        if let Ok(url) = webview.url() {
            let url = url.to_string();
            if url != tab.url && url.starts_with("http") {
                with_tab(app, tab.id, |t| t.url = url);
                changed = true;
            }
        }

        let due = minimized_sleep || (tab.id != active && tab.last_active.elapsed() >= limit);
        if due && !tab.private && !tab.busy && DOWNLOADS.load(Ordering::Relaxed) == 0 {
            if webview.close().is_ok() {
                with_tab(app, tab.id, |t| {
                    t.sleeping = true;
                    t.page_blocked = 0;
                    t.media = None;
                });
                changed = true;
            }
            continue;
        }

        let status_app = app.clone();
        let id = tab.id;
        let _ = webview.eval_with_callback(
            "window.__velo ? window.__velo.status() : null",
            move |json| apply_status(&status_app, id, &json),
        );
    }

    if changed {
        publish(app);
    }
}

#[tauri::command]
async fn set_marks_bar(app: AppHandle, visible: bool) -> Result<(), String> {
    MARKS_BAR.store(visible, Ordering::Relaxed);
    layout(&main_window(&app)?);
    Ok(())
}

// Kart acilmadan once sayfanin goruntusunu alir.
#[cfg(windows)]
#[tauri::command]
async fn page_image(app: AppHandle) -> Result<String, String> {
    let webview = active_webview(&app)?;
    let (tx, rx) = std::sync::mpsc::channel();
    webview
        .with_webview(move |platform| {
            let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
                let _ = tx.send(result.map(|_| json));
                Ok(())
            }));
            unsafe {
                if let Ok(core) = platform.controller().CoreWebView2() {
                    let _ = core.CallDevToolsProtocolMethod(
                        &HSTRING::from("Page.captureScreenshot"),
                        &HSTRING::from(r#"{"format":"jpeg","quality":85}"#),
                        &done,
                    );
                }
            }
        })
        .map_err(|e| e.to_string())?;
    let json = tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(1)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let data = value["data"].as_str().ok_or("goruntu yok")?;
    Ok(format!("data:image/jpeg;base64,{data}"))
}

#[cfg(not(windows))]
#[tauri::command]
async fn page_image(_app: AppHandle) -> Result<String, String> {
    Err("ekran goruntusu bu platformda henuz desteklenmiyor".into())
}

static OVERLAY: AtomicBool = AtomicBool::new(false);

#[tauri::command]
async fn set_overlay(app: AppHandle, visible: bool) -> Result<(), String> {
    OVERLAY.store(visible, Ordering::Relaxed);
    if let Ok(webview) = active_webview(&app) {
        if visible { webview.hide() } else { webview.show() }.map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    linux::layout(&app);
    Ok(())
}

#[cfg(windows)]
fn set_memory_target(app: &AppHandle, low: bool) {
    let Ok(window) = main_window(app) else { return };
    for webview in window.webviews() {
        let Some(id) = webview.label().strip_prefix("tab-").and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if low {
            let playing = with_browser(app, |b| {
                b.tabs
                    .iter()
                    .find(|t| t.id == id)
                    .is_some_and(|t| t.media.as_ref().is_some_and(|m| m.playing))
            });
            if playing {
                continue;
            }
        }
        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        let _ = webview.with_webview(move |platform| unsafe {
            let Ok(core) = platform.controller().CoreWebView2() else { return };
            if low {
                if let Ok(core8) = core.cast::<ICoreWebView2_8>() {
                    let mut audio = windows::core::BOOL::from(false);
                    if core8.IsDocumentPlayingAudio(&mut audio).is_ok() && audio.as_bool() {
                        return;
                    }
                }
            }
            if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                let _ = core19.SetMemoryUsageTargetLevel(level);
            }
        });
    }
}

#[cfg(not(windows))]
fn set_memory_target(_app: &AppHandle, _low: bool) {}

fn wake_active_after_restore(app: &AppHandle) {
    let state = app.state::<Shared>();
    let _ops = lock(&state.ops);
    let wake = with_browser(app, |b| {
        let tab = b.tabs.iter().find(|t| t.id == b.active)?;
        (tab.sleeping && !tab.url.is_empty()).then(|| (tab.id, tab.url.clone()))
    });
    let Some((id, url)) = wake else { return };
    let Ok(url) = Url::parse(&url) else { return };
    if create_webview(app, id, url).is_err() {
        return;
    }
    with_tab(app, id, |t| t.sleeping = false);
    if let Some(webview) = app.get_webview(&label(id)) {
        if OVERLAY.load(Ordering::Relaxed) {
            let _ = webview.hide();
        } else {
            let _ = webview.show();
            let _ = webview.set_focus();
        }
    }
    #[cfg(target_os = "linux")]
    linux::layout(app);
    publish(app);
}

fn handle_minimized(app: &AppHandle, minimized: bool) {
    let changed = {
        let state = app.state::<Shared>();
        let mut since = lock(&state.minimized_at);
        match (minimized, since.is_some()) {
            (true, false) => {
                *since = Some(Instant::now());
                true
            }
            (false, true) => {
                *since = None;
                true
            }
            _ => false,
        }
    };
    if !changed {
        return;
    }
    set_memory_target(app, minimized);
    if !minimized {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            wake_active_after_restore(&app);
        });
    }
}

// --- Guncelleme --------------------------------------------------------------

#[tauri::command]
async fn check_update(app: AppHandle) -> Result<Option<String>, String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?;
    Ok(update.map(|u| u.version))
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    save_session(&app);
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| e.to_string())?;
    app.restart()
}

#[tauri::command]
async fn window_action(app: AppHandle, action: String) -> Result<(), String> {
    let window = main_window(&app)?;
    match action.as_str() {
        "drag" => window.start_dragging(),
        "minimize" => window.minimize(),
        "maximize" => {
            if window.is_maximized().map_err(|e| e.to_string())? {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }
        "close" => window.close(),
        _ => return Err("bilinmeyen pencere islemi".into()),
    }
    .map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Ilk eklenti olmali: ikinci acilis, linki acik pencereye yollar.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(window) = app.get_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            let Some(url) = link_arg(args) else { return };
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app.state::<Shared>();
                let _ops = lock(&state.ops);
                let _ = open_tab(&app, Some(url));
                publish(&app);
            });
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Shared::default())
        .invoke_handler(tauri::generate_handler![
            init,
            new_tab,
            switch_tab,
            close_tab,
            shortcut,
            navigate,
            history_action,
            set_adblock,
            window_action,
            find_in_page,
            set_marks_bar,
            set_overlay,
            page_image,
            check_update,
            install_update,
            clear_data,
            open_downloads,
            set_side_panel,
            move_tab,
            tab_action,
            media_action,
            set_zoom
        ])
        .on_window_event(|window, event| {
            if window.label() == "main"
                && matches!(
                    event,
                    WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
                )
            {
                handle_minimized(window.app_handle(), window.is_minimized().unwrap_or(false));
                layout(window);
                let max = window.is_maximized().unwrap_or(false);
                let _ = window.app_handle().emit_to("main", "maximized", max);
            }
        })
        .setup(|app| {
            sync_accent(app.handle(), true);
            #[cfg(not(debug_assertions))]
            std::thread::spawn(register_browser);
            if let Some(window) = app.get_window("main") {
                window.set_decorations(false)?;
                window.set_title("Velo")?;
            }
            if let Some(ui) = app.get_webview("main") {
                attach_shortcuts(app.handle(), &ui);
            }
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(TICK);
                tick(&handle);
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("VeloBrowser baslatilamadi");
}
