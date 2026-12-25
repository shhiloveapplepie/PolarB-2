//! Thin bridge to the Android Java layer (NativeBridge.call). On the host
//! build every call is a harmless stub so the UI can still be compiled and
//! exercised on a desktop.

use serde_json::{json, Value};

#[cfg(target_os = "android")]
pub fn init(app: &winit::platform::android::activity::AndroidApp) {
    imp::init(app);
}

#[cfg(not(target_os = "android"))]
pub fn init_stub() {}

pub fn call(method: &str, payload: Value) -> Result<Value, String> {
    let text = call_raw(method, &payload.to_string())?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Value::Null);
    }
    let value: Value = serde_json::from_str(trimmed)
        .map_err(|error| format!("bad bridge response for {method}: {error} ({trimmed:.80})"))?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(error.to_string());
    }
    Ok(value)
}

pub fn call_raw(method: &str, payload: &str) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        imp::call(method, payload)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (method, payload);
        Ok(host_response(method).to_string())
    }
}

#[cfg(not(target_os = "android"))]
fn host_response(method: &str) -> Value {
    match method {
        "poll" => json!({
            "ready": false, "playing": false, "buffering": false, "ended": false,
            "positionMs": 0, "durationMs": 0, "gainDb": 0.0, "error": "", "epoch": 0
        }),
        "pollEvents" => json!({ "events": [] }),
        "insets" => json!([0, 0, 0, 0]),
        "tzOffset" => json!(0),
        "sdk" => json!(34),
        "version" => json!("1.0.0"),
        "prompt" => json!({ "cancelled": true }),
        "confirm" => json!({ "cancelled": true }),
        "scanAudio" => json!([]),
        _ => json!({}),
    }
}

pub fn prompt(title: &str, message: &str, initial: &str, password: bool) -> Option<String> {
    let response = call(
        "prompt",
        json!({
            "title": title,
            "message": message,
            "initial": initial,
            "password": password,
        }),
    )
    .ok()?;
    if response.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    response.get("value").and_then(Value::as_str).map(str::to_string)
}

pub fn prompt_multiline(title: &str, message: &str, initial: &str) -> Option<String> {
    let response = call(
        "prompt",
        json!({
            "title": title,
            "message": message,
            "initial": initial,
            "multiline": true,
        }),
    )
    .ok()?;
    if response.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    response.get("value").and_then(Value::as_str).map(str::to_string)
}

pub fn confirm(title: &str, message: &str) -> bool {
    matches!(call("confirm", json!({ "title": title, "message": message })), Ok(v) if v.get("value").is_some())
}

pub fn toast(text: &str) {
    let _ = call("toast", json!({ "text": text }));
}

pub fn open_url(url: &str) {
    let _ = call("openUrl", json!({ "url": url }));
}

pub fn share_text(text: &str) {
    let _ = call("share", json!({ "text": text }));
}

pub fn pick_audio() {
    let _ = call("pickAudio", json!({}));
}

pub fn start_login() {
    let _ = call("startLogin", json!({}));
}

pub fn request_notifications() {
    let _ = call("requestNotifications", json!({}));
}

pub fn request_mic() {
    let _ = call("requestMic", json!({}));
}

pub fn poll() -> Value {
    call("poll", json!({})).unwrap_or_else(|_| {
        json!({ "ready": false, "playing": false, "buffering": false, "ended": false,
                "positionMs": 0, "durationMs": 0, "gainDb": 0.0, "error": "", "epoch": 0 })
    })
}

pub fn poll_events() -> Vec<Value> {
    call("pollEvents", json!({}))
        .ok()
        .and_then(|v| v.get("events").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

pub fn insets() -> [f32; 4] {
    let value = call("insets", json!({})).unwrap_or(Value::Null);
    let arr = value.as_array();
    let get = |i: usize| {
        arr.and_then(|a| a.get(i))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32
    };
    [get(0), get(1), get(2), get(3)]
}

pub fn tz_offset_secs() -> i64 {
    call("tzOffset", json!({}))
        .ok()
        .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
        .unwrap_or(0)
}

#[cfg(target_os = "android")]
mod imp {
    use jni::objects::{GlobalRef, JObject, JString, JValue};
    use jni::sys::jobject;
    use jni::{JavaVM, JNIEnv};
    use std::sync::OnceLock;

    struct Bridge {
        vm: JavaVM,
        activity: GlobalRef,
    }

    static BRIDGE: OnceLock<Bridge> = OnceLock::new();

    pub fn init(app: &winit::platform::android::activity::AndroidApp) {
        let result = (|| -> Result<Bridge, String> {
            let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }
                .map_err(|e| format!("JavaVM: {e}"))?;
            let mut env = vm
                .attach_current_thread_permanently()
                .map_err(|e| format!("attach: {e}"))?;
            let raw = app.activity_as_ptr() as jobject;
            let activity_obj = unsafe { JObject::from_raw(raw) };
            let activity = env
                .new_global_ref(&activity_obj)
                .map_err(|e| format!("activity global ref: {e}"))?;
            Ok(Bridge { vm, activity })
        })();
        match result {
            Ok(bridge) => {
                let _ = BRIDGE.set(bridge);
                log::info!("platform bridge ready");
            }
            Err(error) => log::error!("platform bridge init failed: {error}"),
        }
    }

    pub fn call(method: &str, payload: &str) -> Result<String, String> {
        let bridge = BRIDGE.get().ok_or_else(|| "android bridge not ready".to_string())?;
        let env: JNIEnv = bridge
            .vm
            .attach_current_thread_permanently()
            .map_err(|e| format!("attach: {e}"))?;
        let mut env = env;
        env.with_local_frame::<_, _, jni::errors::Error>(16, |env| {
            let method_s = env.new_string(method)?;
            let payload_s = env.new_string(payload)?;
            let method_obj: &JObject = method_s.as_ref();
            let payload_obj: &JObject = payload_s.as_ref();
            let args = [
                JValue::Object(bridge.activity.as_obj()),
                JValue::Object(method_obj),
                JValue::Object(payload_obj),
            ];
            let result = env.call_static_method(
                "app/polarb/music/NativeBridge",
                "call",
                "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &args,
            )?;
            if env.exception_check()? {
                let _ = env.exception_describe();
                let _ = env.exception_clear();
                return Ok(String::new());
            }
            let obj = result.l()?;
            let js = JString::from(obj);
            let java_str = env.get_string(&js)?;
            Ok(String::from(java_str))
        })
        .map_err(|e| format!("JNI call {method}: {e}"))
    }
}
