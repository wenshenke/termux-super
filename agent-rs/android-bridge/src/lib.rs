//! JNI bridge between the Android app (`com.termux.app.agent.AgentNativeBridge`)
//! and the agent runtime.
//!
//! M0 scope: minimal real lifecycle state plus the four JNI entry points
//! required by the Java side. The runtime kernel itself arrives in later
//! milestones and lives outside this crate.

use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jlong, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use std::sync::Mutex;

/// Pure, JNI-free bridge state and helpers. Kept separate so the decision
/// logic can be exercised by host-side unit tests without a JVM.
mod core {
    /// Payload returned to the Java side for every M0 command: the command is
    /// accepted but produces no synchronous reply yet; results arrive on the
    /// event stream in later milestones.
    pub const COMMAND_REPLY: &str = "{}";

    /// Decide whether a non-null config JSON payload is acceptable to start
    /// the bridge. A missing/blank payload is rejected.
    pub fn handle_config(config: &str) -> bool {
        !config.trim().is_empty()
    }

    /// Minimal bridge state retained across JNI calls. M0 stores only the
    /// accepted config JSON; later milestones replace this with the runtime
    /// assembly.
    #[derive(Default)]
    pub struct BridgeState {
        config: Option<String>,
    }

    impl BridgeState {
        pub const fn new() -> Self {
            Self { config: None }
        }

        /// Accept `config` and record it. Returns `false` for blank payloads
        /// without touching the previously stored state.
        pub fn start(&mut self, config: &str) -> bool {
            if !handle_config(config) {
                return false;
            }
            self.config = Some(config.to_owned());
            true
        }

        /// Drop all retained state.
        pub fn shutdown(&mut self) {
            self.config = None;
        }

        /// Currently retained config, if any. Exposed for unit tests; the M0
        /// JNI layer does not read state back.
        #[cfg(test)]
        pub fn config(&self) -> Option<&str> {
            self.config.as_deref()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn handle_config_rejects_empty_and_blank() {
            assert!(!handle_config(""));
            assert!(!handle_config("   "));
            assert!(!handle_config("\t\n  "));
        }

        #[test]
        fn handle_config_accepts_payload() {
            assert!(handle_config("{}"));
            assert!(handle_config("  {\"homeDir\":\"/data/data/com.termux\"}  "));
        }

        #[test]
        fn state_start_rejects_blank_and_keeps_previous() {
            let mut state = BridgeState::new();
            assert!(state.config().is_none());

            assert!(!state.start(""));
            assert!(state.config().is_none());

            assert!(state.start("{\"debug\":true}"));
            assert_eq!(state.config(), Some("{\"debug\":true}"));

            assert!(!state.start("   "));
            assert_eq!(state.config(), Some("{\"debug\":true}"));
        }

        #[test]
        fn state_shutdown_clears_retained_config() {
            let mut state = BridgeState::new();
            assert!(state.start("{\"versionName\":\"0.119.0-beta.3\"}"));
            state.shutdown();
            assert!(state.config().is_none());
        }

        #[test]
        fn command_reply_is_empty_object() {
            assert_eq!(COMMAND_REPLY, "{}");
        }
    }
}

/// Process-wide bridge state, guarded by a mutex.
static STATE: Mutex<core::BridgeState> = Mutex::new(core::BridgeState::new());

/// Lightweight logger: Android logcat on device, stderr on host (for local
/// checks and tests).
#[cfg(target_os = "android")]
mod log {
    use std::ffi::CString;
    use std::os::raw::c_char;

    const ANDROID_LOG_INFO: i32 = 4;

    #[link(name = "log")]
    extern "C" {
        fn __android_log_print(priority: i32, tag: *const c_char, fmt: *const c_char, ...) -> i32;
    }

    pub fn info(tag: &str, msg: &str) {
        let tag = CString::new(tag).unwrap_or_default();
        let fmt = CString::new("%s").unwrap_or_default();
        let msg = CString::new(msg).unwrap_or_default();
        // SAFETY: one `c_char*` variadic argument matching the `%s` format;
        // both C strings are valid NUL-terminated pointers for the call.
        unsafe {
            __android_log_print(ANDROID_LOG_INFO, tag.as_ptr(), fmt.as_ptr(), msg.as_ptr());
        }
    }
}

#[cfg(not(target_os = "android"))]
mod log {
    pub fn info(tag: &str, msg: &str) {
        eprintln!("[{}] {}", tag, msg);
    }
}

/// `AgentNativeBridge.nativeStart(String) -> boolean`
///
/// Accepts a non-blank config JSON and records it; rejects null/blank input.
#[no_mangle]
pub extern "system" fn Java_com_termux_app_agent_AgentNativeBridge_nativeStart(
    mut env: JNIEnv,
    _class: JClass,
    config: JString,
) -> jboolean {
    if config.is_null() {
        return JNI_FALSE;
    }

    let payload: String = match env.get_string(&config) {
        Ok(value) => String::from(value),
        Err(_) => return JNI_FALSE,
    };

    let mut state = match STATE.lock() {
        Ok(guard) => guard,
        Err(_) => return JNI_FALSE,
    };

    if !state.start(&payload) {
        return JNI_FALSE;
    }

    log::info("AgentNativeBridge", "nativeStart ok");
    JNI_TRUE
}

/// `AgentNativeBridge.nativeSendCommand(String) -> String`
///
/// M0 acknowledges every command with an empty JSON object; the command
/// payload itself is not interpreted yet.
#[no_mangle]
pub extern "system" fn Java_com_termux_app_agent_AgentNativeBridge_nativeSendCommand(
    env: JNIEnv,
    _class: JClass,
    _command: JString,
) -> jstring {
    match env.new_string(core::COMMAND_REPLY) {
        Ok(reply) => reply.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `AgentNativeBridge.nativeNextEvent(long) -> String`
///
/// M0 has no event pump yet, so there is never an event to return: the
/// returned jstring is a null pointer, matching the Java side's expectation
/// of "no event available".
#[no_mangle]
pub extern "system" fn Java_com_termux_app_agent_AgentNativeBridge_nativeNextEvent(
    _env: JNIEnv,
    _class: JClass,
    _timeout_ms: jlong,
) -> jstring {
    std::ptr::null_mut()
}

/// `AgentNativeBridge.nativeShutdown()`
///
/// Releases all retained bridge state.
#[no_mangle]
pub extern "system" fn Java_com_termux_app_agent_AgentNativeBridge_nativeShutdown(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Ok(mut state) = STATE.lock() {
        state.shutdown();
    }
    log::info("AgentNativeBridge", "shutdown");
}
