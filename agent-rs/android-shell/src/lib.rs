//! `android-shell` — Android JNI host for the agent runtime and UI page layer.
//!
//! The crate exposes the `Java_com_termux_app_agent_AgentNativeBridge_*` native
//! functions, assembles the kernel runtime on first init, owns the shared
//! [`UiApp`], routes touch / IME / key input into the page layer and dispatches
//! the resulting [`UiAction`]s back through the Java side.

#![allow(clippy::too_many_arguments)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::undocumented_unsafe_blocks)]

mod bootstrap;
mod bridges;
mod dispatch;
mod fallback_models;
mod files_controller;
mod files_logic;
mod files_service;
mod files_shared;
mod fonts;
mod native_bridge;
mod render_bits;
mod state;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use crate::files_shared::FilesShared;

use bridge_api::BrowserBridge;
use jni::objects::{JClass, JObject, JString};
use jni::sys::{jboolean, jint, jlong, jstring};
use jni::{JNIEnv, JavaVM};
use serde_json::{json, Value};
use ui_core::geometry::Point;
use ui_core::prefs::UiPrefs;
use ui_pages::UiApp;
use ui_pages::{
    PAGE_AGENT, PAGE_BROWSER_FULLSCREEN_BOTTOM, PAGE_BROWSER_FULLSCREEN_TOP, PAGE_BROWSER_PANEL,
    PAGE_FILES, PAGE_TERMINAL_CHROME,
};

use state::{ShellPaths, ShellState};

// ---------------------------------------------------------------------------
// JNI_OnLoad
// ---------------------------------------------------------------------------

/// Store the process JavaVM so background threads can attach on demand.
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn JNI_OnLoad(
    vm: *mut jni::sys::JavaVM,
    _reserved: *mut std::os::raw::c_void,
) -> jint {
    if let Ok(java_vm) = unsafe { JavaVM::from_raw(vm) } {
        native_bridge::store_vm(java_vm);
    }
    jni::sys::JNI_VERSION_1_6
}

// ---------------------------------------------------------------------------
// nativeInit
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeInit(
    mut env: JNIEnv,
    _class: JClass,
    files_dir: JString,
    cache_dir: JString,
    home_dir: JString,
    prefix_dir: JString,
    native_lib_dir: JString,
    version_name: JString,
    mode: jint,
) -> jboolean {
    let files_dir =
        native_bridge::java_string(&mut env, JObject::from(files_dir)).unwrap_or_default();
    let cache_dir =
        native_bridge::java_string(&mut env, JObject::from(cache_dir)).unwrap_or_default();
    let home_dir =
        native_bridge::java_string(&mut env, JObject::from(home_dir)).unwrap_or_default();
    let prefix_dir =
        native_bridge::java_string(&mut env, JObject::from(prefix_dir)).unwrap_or_default();
    let native_lib_dir =
        native_bridge::java_string(&mut env, JObject::from(native_lib_dir)).unwrap_or_default();
    let version_name =
        native_bridge::java_string(&mut env, JObject::from(version_name)).unwrap_or_default();

    let paths = ShellPaths {
        files_dir: PathBuf::from(&files_dir),
        cache_dir: PathBuf::from(&cache_dir),
        home_dir: PathBuf::from(&home_dir),
        prefix_dir: PathBuf::from(&prefix_dir),
        native_lib_dir,
        version_name,
    };

    let prefs = UiPrefs::load(&paths.files_dir.join("ui-prefs.json")).unwrap_or_default();
    let system_dark = state::system_dark();
    let mut app = UiApp::new(prefs.clone(), system_dark);
    let loaded_fonts = fonts::inject_fonts(&mut app);
    tracing::debug!(target: "android_shell", fonts = loaded_fonts, "font injection done");

    if mode == 1 {
        let state = ShellState {
            mode,
            paths,
            app: std::sync::Mutex::new(app),
            prefs: prefs.clone(),
            runtime: None,
            handle: None,
            browser_queue: std::sync::Mutex::new(VecDeque::new()),
            terminal_cache: std::sync::Mutex::new(Vec::new()),
            skills_dir: None,
            model_options: Vec::new(),
            degraded: false,
            skills: Default::default(),
            gesture: Default::default(),
            density: std::sync::Mutex::new(1.0),
            files: Arc::new(FilesShared::new()),
        };
        *state::lock() = Some(state);
        return jboolean::from(true);
    }

    let skills_dir = paths.files_dir.join("skills");

    match bootstrap::assemble_runtime(&paths) {
        Ok((runtime, handle, model_options, degraded, shell)) => {
            let pump_handle = handle.clone();
            let skills = bootstrap::build_registry(&paths);
            let state = ShellState {
                mode,
                paths,
                app: std::sync::Mutex::new(app),
                prefs: prefs.clone(),
                runtime: Some(runtime),
                handle: Some(handle),
                browser_queue: std::sync::Mutex::new(VecDeque::new()),
                terminal_cache: std::sync::Mutex::new(Vec::new()),
                skills_dir: Some(skills_dir),
                model_options,
                degraded,
                skills,
                gesture: Default::default(),
                density: std::sync::Mutex::new(1.0),
                files: Arc::new(FilesShared::new()),
            };
            *state::lock() = Some(state);
            {
                let state_ref = state::lock();
                state_ref
                    .as_ref()
                    .expect("state just stored")
                    .files
                    .set_shell(shell);
            }
            bootstrap::bootstrap(state::lock().as_ref().expect("state just stored"));
            bootstrap::spawn_pump(pump_handle);
        }
        Err(err) => {
            tracing::warn!(target: "android_shell", "runtime assembly failed: {err}");
            let state = ShellState {
                mode,
                paths,
                app: std::sync::Mutex::new(app),
                prefs: prefs.clone(),
                runtime: None,
                handle: None,
                browser_queue: std::sync::Mutex::new(VecDeque::new()),
                terminal_cache: std::sync::Mutex::new(Vec::new()),
                skills_dir: None,
                model_options: Vec::new(),
                degraded: true,
                skills: Default::default(),
                gesture: Default::default(),
                density: std::sync::Mutex::new(1.0),
                files: Arc::new(FilesShared::new()),
            };
            *state::lock() = Some(state);
            files_controller::post_notice("运行环境启动失败：部分功能不可用，请查看配置后重试");
        }
    }

    jboolean::from(true)
}

// ---------------------------------------------------------------------------
// nativeSendCommand
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeSendCommand(
    mut env: JNIEnv,
    _class: JClass,
    command_json: JString,
) -> jstring {
    let raw = native_bridge::java_string(&mut env, JObject::from(command_json)).unwrap_or_default();
    let state = state::lock();
    let Some(state) = state.as_ref() else {
        return reply_to_env(&mut env, &runtime_closed_reply());
    };
    let Some(handle) = state.handle.clone() else {
        return reply_to_env(&mut env, &runtime_closed_reply());
    };

    let command: agent_protocol::AgentCommand = match serde_json::from_str(&raw) {
        Ok(cmd) => cmd,
        Err(err) => {
            let reply = agent_runtime::CommandReply {
                ok: false,
                data: json!({}),
                error: Some(agent_runtime::ReplyError {
                    code: "bad_command".to_owned(),
                    message: format!("无法解析命令 JSON：{err}"),
                    hint: None,
                }),
            };
            return reply_to_env(&mut env, &reply);
        }
    };

    let reply = handle.send_command_blocking(command);
    dispatch::process_reply(&reply);
    reply_to_env(&mut env, &reply)
}

fn runtime_closed_reply() -> agent_runtime::CommandReply {
    agent_runtime::CommandReply {
        ok: false,
        data: json!({}),
        error: Some(agent_runtime::ReplyError {
            code: "runtime_not_ready".to_owned(),
            message: "运行时尚未就绪".to_owned(),
            hint: None,
        }),
    }
}

fn reply_to_env(env: &mut JNIEnv, reply: &agent_runtime::CommandReply) -> jstring {
    let serialized = serde_json::to_string(reply).unwrap_or_else(|_| "{\"ok\":false}".to_owned());
    env.new_string(serialized)
        .map(|j| j.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

// ---------------------------------------------------------------------------
// nativeSetSystemDarkMode
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeSetSystemDarkMode(
    _env: JNIEnv,
    _class: JClass,
    dark: jboolean,
) {
    let dark = state::set_system_dark(dark != 0);
    let guard = state::lock();
    if let Some(state) = guard.as_ref() {
        {
            let mut app = state.app.lock().unwrap_or_else(|e| e.into_inner());
            app.apply_prefs(state.prefs.clone(), dark);
        }
        dispatch::notify_page(1);
        dispatch::notify_page(3);
        dispatch::notify_page(4);
        dispatch::notify_page(40);
        dispatch::notify_page(41);
        dispatch::notify_page(50);
    }
}

// ---------------------------------------------------------------------------
// nativeSetUiAttached
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeSetUiAttached(
    _env: JNIEnv,
    _class: JClass,
    attached: jboolean,
) {
    let state = state::lock();
    if let Some(state) = state.as_ref() {
        if let Some(handle) = &state.handle {
            handle.set_ui_attached(attached != 0);
        }
    }
}

// ---------------------------------------------------------------------------
// nativeRenderPage
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeRenderPage(
    mut env: JNIEnv,
    _class: JClass,
    page_id: jint,
    bitmap: JObject,
    density: jni::sys::jfloat,
    time_ms: jlong,
) -> jboolean {
    let state = state::lock();
    let Some(state) = state.as_ref() else {
        return jboolean::from(false);
    };

    let width = bitmap_width(&mut env, &bitmap).unwrap_or(0);
    let height = bitmap_height(&mut env, &bitmap).unwrap_or(0);
    if width == 0 || height == 0 {
        return jboolean::from(false);
    }
    if !renderable(state.mode, page_id) {
        return jboolean::from(false);
    }

    *state.density.lock().unwrap_or_else(|e| e.into_inner()) = density;

    let actions = {
        let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
        let result = guard.render_page(page_id, width, height, density, time_ms as u64);
        let written = render_bits::write_bitmap(&mut env, bitmap, result.canvas);
        if !written {
            return jboolean::from(false);
        }
        result.actions
    };
    dispatch::dispatch(actions);
    jboolean::from(true)
}

fn renderable(mode: i32, page_id: i32) -> bool {
    match page_id {
        PAGE_AGENT
        | PAGE_FILES
        | PAGE_BROWSER_PANEL
        | PAGE_TERMINAL_CHROME
        | PAGE_BROWSER_FULLSCREEN_TOP
        | PAGE_BROWSER_FULLSCREEN_BOTTOM => {
            if mode == 1 {
                matches!(
                    page_id,
                    PAGE_BROWSER_FULLSCREEN_TOP | PAGE_BROWSER_FULLSCREEN_BOTTOM
                )
            } else {
                true
            }
        }
        _ => false,
    }
}

fn bitmap_width(env: &mut JNIEnv, bitmap: &JObject) -> Option<u32> {
    env.call_method(bitmap, "getWidth", "()I", &[])
        .ok()
        .and_then(|v| v.i().ok())
        .map(|v| v as u32)
}

fn bitmap_height(env: &mut JNIEnv, bitmap: &JObject) -> Option<u32> {
    env.call_method(bitmap, "getHeight", "()I", &[])
        .ok()
        .and_then(|v| v.i().ok())
        .map(|v| v as u32)
}

// ---------------------------------------------------------------------------
// nativeTouchEvent
// ---------------------------------------------------------------------------

const TAP_SLOP_DP: f32 = 8.0;

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeTouchEvent(
    _env: JNIEnv,
    _class: JClass,
    page_id: jint,
    action: jint,
    _pointer_id: jint,
    x: jni::sys::jfloat,
    y: jni::sys::jfloat,
    _time_ms: jlong,
) {
    let state = state::lock();
    let Some(state) = state.as_ref() else { return };
    let density = *state.density.lock().unwrap_or_else(|e| e.into_inner());
    let density = if density > 0.0 { density } else { 1.0 };
    let point = Point {
        x: x / density,
        y: y / density,
    };

    let mut gesture = state.gesture.lock().unwrap_or_else(|e| e.into_inner());
    let actions = match action {
        // ACTION_DOWN
        0 => {
            gesture.down = Some((point.x, point.y));
            gesture.last = (point.x, point.y);
            gesture.moved = false;
            if page_id == PAGE_FILES {
                let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
                guard.files_pan_start(point);
            }
            Vec::new()
        }
        // ACTION_MOVE
        1 => {
            let Some((down_x, down_y)) = gesture.down else {
                return;
            };
            let dx = point.x - gesture.last.0;
            let dy = point.y - gesture.last.1;
            let total_dx = point.x - down_x;
            let total_dy = point.y - down_y;
            if (total_dx * total_dx + total_dy * total_dy).sqrt() > TAP_SLOP_DP {
                gesture.moved = true;
            }
            let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
            match page_id {
                PAGE_AGENT | PAGE_BROWSER_PANEL => guard.pan_agent(dy),
                PAGE_FILES => {
                    if guard.files().divider_dragging() {
                        guard.files_drag_divider(dx);
                    } else {
                        guard.pan_files(dx, dy);
                    }
                }
                _ => {}
            }
            gesture.last = (point.x, point.y);
            Vec::new()
        }
        // ACTION_UP
        2 => {
            if page_id == PAGE_FILES {
                let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
                guard.files_pan_end();
            }
            if !gesture.moved {
                let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
                guard.tap(page_id, point)
            } else {
                Vec::new()
            }
        }
        // ACTION_CANCEL
        _ => Vec::new(),
    };
    gesture.down = None;
    gesture.moved = false;
    dispatch::dispatch(actions);
}

// ---------------------------------------------------------------------------
// nativeImeCommand
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeImeCommand(
    mut env: JNIEnv,
    _class: JClass,
    _page_id: jint,
    method: JString,
    args_json: JString,
) -> jstring {
    let method = native_bridge::java_string(&mut env, JObject::from(method)).unwrap_or_default();
    let args_raw =
        native_bridge::java_string(&mut env, JObject::from(args_json)).unwrap_or_default();
    let args: Value = serde_json::from_str(&args_raw).unwrap_or_else(|_| json!({}));

    let state = state::lock();
    let Some(state) = state.as_ref() else {
        return empty_reply(&mut env);
    };

    let response = match method.as_str() {
        "focus" => Ok(json!({})),
        "setComposing" => {
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let offset = args
                .get("newCursorPosition")
                .and_then(|v| v.as_u64())
                .unwrap_or(text.len() as u64) as usize;
            state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ime_set_composing(text, offset);
            Ok(json!({}))
        }
        "commit" => {
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ime_commit(text);
            Ok(json!({}))
        }
        "finishComposing" => {
            state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ime_finish_composing();
            Ok(json!({}))
        }
        "deleteSurroundingText" => {
            let before = args
                .get("beforeLength")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let after = args
                .get("afterLength")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ime_delete_surrounding(before, after);
            Ok(json!({}))
        }
        "getTextBeforeCursor" => {
            let text = state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ime_text_before_cursor()
                .to_owned();
            Ok(json!({ "text": text }))
        }
        "getTextAfterCursor" => {
            let text = state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ime_text_after_cursor()
                .to_owned();
            Ok(json!({ "text": text }))
        }
        "getSelectedText" => {
            let text = state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .agent()
                .input()
                .selected_text()
                .to_owned();
            Ok(json!({ "text": text }))
        }
        "setSelection" => {
            // The page facade only exposes a read-only editor view today; the
            // range selection is a recorded gap (see final report).
            Ok(json!({}))
        }
        "insert" => {
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            state
                .app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ime_insert(text);
            Ok(json!({}))
        }
        "browserState" => apply_browser_state(state, &args),
        "keyEvent" | "editorAction" => Ok(json!({})),
        other => {
            tracing::debug!(target: "android_shell", method = other, "unknown IME command");
            Ok(json!({}))
        }
    };

    let response = response.unwrap_or_else(|e| json!({ "error": e }));
    let serialized = serde_json::to_string(&response).unwrap_or_else(|_| "{}".to_owned());
    env.new_string(serialized)
        .map(|j| j.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn empty_reply(env: &mut JNIEnv) -> jstring {
    env.new_string("{}")
        .map(|j| j.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn apply_browser_state(state: &ShellState, args: &Value) -> Result<Value, String> {
    let url = args
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let secure = args
        .get("secure")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let can_back = args
        .get("canBack")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let can_forward = args
        .get("canForward")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
    guard.set_browser_page(url, title, secure);
    guard.set_browser_navigable(can_back, can_forward);
    Ok(json!({}))
}

// ---------------------------------------------------------------------------
// nativeHandleKey
// ---------------------------------------------------------------------------

const KEYCODE_BACK: jint = 4;
const ACTION_UP: jint = 1;

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeHandleKey(
    _env: JNIEnv,
    _class: JClass,
    page_id: jint,
    key_code: jint,
    action: jint,
) -> jboolean {
    if key_code != KEYCODE_BACK || action != ACTION_UP {
        return jboolean::from(false);
    }
    let state = state::lock();
    let Some(state) = state.as_ref() else {
        return jboolean::from(false);
    };
    let actions = state
        .app
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .back(page_id);
    dispatch::dispatch(actions);
    jboolean::from(true)
}

// ---------------------------------------------------------------------------
// nativeOnAppForeground
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeOnAppForeground(
    _env: JNIEnv,
    _class: JClass,
    attached: jboolean,
) {
    let state = state::lock();
    if let Some(state) = state.as_ref() {
        if let Some(handle) = &state.handle {
            handle.set_ui_attached(attached != 0);
        }
    }
}

// ---------------------------------------------------------------------------
// nativeOnBrowserEvent
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeOnBrowserEvent(
    mut env: JNIEnv,
    _class: JClass,
    event_json: JString,
) {
    let raw = native_bridge::java_string(&mut env, JObject::from(event_json)).unwrap_or_default();
    let event: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let url = event
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    // Refresh the browser panel tabs off the callback thread.
    std::thread::spawn(move || {
        let browser = bridges::JniBrowserBridge;
        if let Ok(tabs) = futures::executor::block_on(browser.tabs_list()) {
            let views: Vec<ui_pages::BrowserTabView> = tabs
                .into_iter()
                .map(|tab| ui_pages::BrowserTabView {
                    id: tab.tab_id,
                    title: tab.title,
                    url: tab.url,
                    agent_controlled: tab.is_agent_busy,
                    thumbnail_path: tab.screenshot_path,
                })
                .collect();
            let state = state::lock();
            if let Some(state) = state.as_ref() {
                let mut guard = state.app.lock().unwrap_or_else(|e| e.into_inner());
                guard.set_browser_tabs(views);
                if !url.is_empty() {
                    guard.browser_set_address(url);
                }
                guard.browser_set_process_status(true, None);
                drop(guard);
                dispatch::notify_page(4);
            }
        }
    });
}

// ---------------------------------------------------------------------------
// nativePollBrowserUiAction
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativePollBrowserUiAction(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let state = state::lock();
    let Some(state) = state.as_ref() else {
        return empty_reply(&mut env);
    };
    let next = state
        .browser_queue
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pop_front();
    match next {
        Some(json) => env
            .new_string(json)
            .map(|j| j.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

// ---------------------------------------------------------------------------
// nativeBrowserState (declared in AgentNativeBridge on the Java side)
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeBrowserState(
    mut env: JNIEnv,
    _class: JClass,
    state_json: JString,
) -> jstring {
    let raw = native_bridge::java_string(&mut env, JObject::from(state_json)).unwrap_or_default();
    let args: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let state = state::lock();
    if let Some(state) = state.as_ref() {
        let _ = apply_browser_state(state, &args);
    }
    empty_reply(&mut env)
}

// ---------------------------------------------------------------------------
// nativeShutdown
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn Java_com_termux_app_agent_AgentNativeBridge_nativeShutdown(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(state) = state::take() {
        if let Some(runtime) = state.runtime {
            std::thread::spawn(move || {
                futures::executor::block_on(runtime.shutdown());
            });
        }
    }
}
