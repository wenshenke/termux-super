//! JNI plumbing helpers: JavaVM storage, background-thread attachment, and
//! thin wrappers around static Java method dispatch.

use std::sync::OnceLock;

use jni::objects::{JObject, JString, JValue, JValueOwned};
use jni::{JNIEnv, JavaVM};

static JAVA_VM: OnceLock<JavaVM> = OnceLock::new();

/// Save the process-wide JavaVM handed to us by `JNI_OnLoad`.
pub fn store_vm(vm: JavaVM) {
    let _ = JAVA_VM.set(vm);
}

/// Convert a nullable Java string to a Rust string.
pub fn java_string(env: &mut JNIEnv, obj: JObject) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    let jstr = JString::from(obj);
    let java = env.get_string(&jstr).ok()?;
    Some(std::borrow::Cow::from(&java).into_owned())
}

/// Build an owned object argument wrapping a Java string.
pub fn owned_string<'local>(env: &mut JNIEnv<'local>, text: &str) -> Option<JValueOwned<'local>> {
    let j = env.new_string(text).ok()?;
    Some(JValueOwned::Object(JObject::from(j)))
}

/// Run `f` with a JNIEnv on the current thread, attaching to the VM if needed.
///
/// Used by background runtime workers that never enter through a JNI entry:
/// attaching on demand keeps the JNIEnv valid for the duration of `f`, and the
/// guard detaches on drop.
pub fn with_attached<F, R>(f: F) -> Option<R>
where
    F: FnOnce(&mut JNIEnv) -> R,
{
    let vm = JAVA_VM.get()?;
    let mut guard = vm.attach_current_thread().ok()?;
    Some(f(&mut guard))
}

/// Call a static `void` method; any pending Java exception is cleared.
pub fn call_static_void<'local>(
    env: &mut JNIEnv<'local>,
    class: &str,
    method: &str,
    sig: &str,
    args: &[JValueOwned<'local>],
) {
    let _ = dispatch(env, class, method, sig, args);
}

/// Call a static method returning a Java string (possibly null).
pub fn call_static_string<'local>(
    env: &mut JNIEnv<'local>,
    class: &str,
    method: &str,
    sig: &str,
    args: &[JValueOwned<'local>],
) -> Option<String> {
    let value = dispatch(env, class, method, sig, args)?;
    let obj = value.l().ok()?;
    java_string(env, obj)
}

/// Call a static method returning a boolean; defaults to `false` on failure.
pub fn call_static_bool<'local>(
    env: &mut JNIEnv<'local>,
    class: &str,
    method: &str,
    sig: &str,
    args: &[JValueOwned<'local>],
) -> bool {
    match dispatch(env, class, method, sig, args) {
        Some(value) => value.b().map(|b| b != 0).unwrap_or(false),
        None => false,
    }
}

fn dispatch<'local>(
    env: &mut JNIEnv<'local>,
    class: &str,
    method: &str,
    sig: &str,
    args: &[JValueOwned<'local>],
) -> Option<JValueOwned<'local>> {
    let borrowed: Vec<JValue> = args.iter().map(|arg| arg.borrow()).collect();
    let result = env.call_static_method(class, method, sig, &borrowed);
    if result.is_err() {
        if let Ok(true) = env.exception_check() {
            let _ = env.exception_clear();
        }
        return None;
    }
    result.ok()
}
