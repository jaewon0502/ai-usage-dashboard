//! The few things asked of the browser itself.

use nuri_api::{Board, Year};
use serde::de::DeserializeOwned;
use wasm_bindgen::{prelude::*, JsCast};
use wasm_bindgen_futures::JsFuture;

fn window() -> web_sys::Window {
    web_sys::window().expect("runs in a page")
}

pub fn now_ms() -> i64 {
    js_sys::Date::now() as i64
}

pub fn hidden() -> bool {
    window().document().is_some_and(|d| d.hidden())
}

pub fn reduced_motion() -> bool {
    window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|m| m.matches())
}

pub fn hash() -> String {
    let hash = window().location().hash().unwrap_or_default();
    hash.trim_start_matches('#').to_string()
}

pub fn go(hash: &str) {
    let _ = window().location().set_hash(hash);
}

pub fn scroll_top() {
    window().scroll_to_with_x_and_y(0.0, 0.0);
}

pub fn stored(key: &str) -> Option<String> {
    window().local_storage().ok()??.get_item(key).ok()?
}

pub fn store(key: &str, value: &str) {
    if let Ok(Some(storage)) = window().local_storage() {
        let _ = storage.set_item(key, value);
    }
}

pub fn set_theme(theme: &str) {
    if let Some(root) = window().document().and_then(|d| d.document_element()) {
        let _ = root.set_attribute("data-theme", theme);
    }
}

/// Runs for the life of the page, so the closure is never dropped.
pub fn on_hash_change(f: impl FnMut() + 'static) {
    let f = Closure::<dyn FnMut()>::new(f);
    let _ = window().add_event_listener_with_callback("hashchange", f.as_ref().unchecked_ref());
    f.forget();
}

/// Plain key presses outside form fields, without modifier keys.
pub fn on_key(mut f: impl FnMut(String) + 'static) {
    let f = Closure::<dyn FnMut(_)>::new(move |e: web_sys::KeyboardEvent| {
        if !(e.meta_key() || e.ctrl_key() || e.alt_key()) {
            f(e.key());
        }
    });
    let _ = window().add_event_listener_with_callback("keydown", f.as_ref().unchecked_ref());
    f.forget();
}

/// Where the pointer is from the middle of an element, each way from -1 to 1.
/// Coarse steps: tiny moves cause no redraw.
pub fn on_pointer(id: &'static str, mut f: impl FnMut((f64, f64)) + 'static) {
    let f = Closure::<dyn FnMut(_)>::new(move |e: web_sys::MouseEvent| {
        let Some(target) = window().document().and_then(|d| d.get_element_by_id(id)) else {
            return;
        };
        let rect = target.get_bounding_client_rect();
        let pull = |at: i32, start: f64, size: f64| {
            let far = (f64::from(at) - start - size / 2.0) / 260.0;
            (far.clamp(-1.0, 1.0) * 8.0).round() / 8.0
        };
        f((
            pull(e.client_x(), rect.left(), rect.width()),
            pull(e.client_y(), rect.top(), rect.height()),
        ));
    });
    let _ = window().add_event_listener_with_callback("mousemove", f.as_ref().unchecked_ref());
    f.forget();
}

pub async fn load() -> Result<Board, String> {
    get("/api/board").await
}

pub async fn load_years() -> Result<Vec<Year>, String> {
    get("/api/years").await
}

async fn get<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    let text = |e: JsValue| format!("{e:?}");
    let reply = JsFuture::from(window().fetch_with_str(path))
        .await
        .map_err(text)?;
    let reply: web_sys::Response = reply.dyn_into().map_err(text)?;
    if !reply.ok() {
        return Err(format!("status {}", reply.status()));
    }
    let body = JsFuture::from(reply.text().map_err(text)?)
        .await
        .map_err(text)?;
    serde_json::from_str(&body.as_string().unwrap_or_default()).map_err(|e| e.to_string())
}
