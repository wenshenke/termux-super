//! Pixel copying from the UI canvas into the host bitmap. The row copy is a
//! pure function covered by unit tests; the Android bitmap lock/unlock lives in
//! the target-gated native module.

use ui_core::Canvas;

/// Copy `width * height` RGBA rows from source to destination buffers.
///
/// Returns `false` when either stride is too small for the width or the
/// buffers are shorter than the requested dimensions.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn copy_rows(
    src: &[u8],
    src_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    width: usize,
    height: usize,
) -> bool {
    let per_row = width.saturating_mul(4);
    if per_row == usize::MAX || src_stride < per_row || dst_stride < per_row {
        return false;
    }
    if src.len() < height.saturating_sub(1) * src_stride + per_row {
        return false;
    }
    if dst.len() < height.saturating_sub(1) * dst_stride + per_row {
        return false;
    }
    for y in 0..height {
        let src_start = y * src_stride;
        let dst_start = y * dst_stride;
        dst[dst_start..dst_start + per_row].copy_from_slice(&src[src_start..src_start + per_row]);
    }
    true
}

/// Write the current canvas pixels into the host bitmap.
///
/// On Android this goes through `jnigraphics`; on other targets the shell has
/// no bitmap to write into, so this returns `false`.
#[cfg(target_os = "android")]
pub fn write_bitmap(env: &mut jni::JNIEnv, bitmap: jni::objects::JObject, canvas: &Canvas) -> bool {
    use jni::sys::jobject;
    use std::os::raw::c_void;

    #[repr(C)]
    struct AndroidBitmapInfo {
        width: u32,
        height: u32,
        stride: u32,
        format: i32,
        _reserved0: u32,
        _reserved1: *mut c_void,
    }

    const ANDROID_BITMAP_FORMAT_RGBA_8888: i32 = 1;

    #[link(name = "jnigraphics")]
    extern "C" {
        fn AndroidBitmap_getInfo(
            env: *mut c_void,
            bitmap: jobject,
            info: *mut AndroidBitmapInfo,
        ) -> i32;
        fn AndroidBitmap_lockPixels(
            env: *mut c_void,
            bitmap: jobject,
            pixels: *mut *mut c_void,
        ) -> i32;
        fn AndroidBitmap_unlockPixels(env: *mut c_void, bitmap: jobject) -> i32;
    }

    let env_ptr = env.get_raw() as *mut c_void;
    let jobject = bitmap.into_raw();

    let mut info = AndroidBitmapInfo {
        width: 0,
        height: 0,
        stride: 0,
        format: 0,
        _reserved0: 0,
        _reserved1: std::ptr::null_mut(),
    };
    let status = unsafe { AndroidBitmap_getInfo(env_ptr, jobject, &mut info) };
    if status != 0 || info.format != ANDROID_BITMAP_FORMAT_RGBA_8888 {
        return false;
    }
    if info.width != canvas.width() || info.height != canvas.height() {
        return false;
    }

    let mut pixels: *mut c_void = std::ptr::null_mut();
    let status = unsafe { AndroidBitmap_lockPixels(env_ptr, jobject, &mut pixels) };
    if status != 0 || pixels.is_null() {
        return false;
    }

    let dst_len = info.height as usize * info.stride as usize;
    let dst = unsafe { std::slice::from_raw_parts_mut(pixels as *mut u8, dst_len) };
    let ok = copy_rows(
        canvas.pixels(),
        canvas.stride(),
        dst,
        info.stride as usize,
        info.width as usize,
        info.height as usize,
    );
    unsafe {
        AndroidBitmap_unlockPixels(env_ptr, jobject);
    }
    ok
}

/// Non-Android fallback: there is no host bitmap to write into.
#[cfg(not(target_os = "android"))]
pub fn write_bitmap(
    _env: &mut jni::JNIEnv,
    _bitmap: jni::objects::JObject,
    _canvas: &Canvas,
) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_basic_rows() {
        let src = vec![0x11u8; 16 * 8];
        let mut dst = vec![0u8; 16 * 8];
        assert!(copy_rows(&src, 16, &mut dst, 16, 4, 8));
        assert_eq!(&src[..16], &dst[..16]);
    }

    #[test]
    fn rejects_short_buffers() {
        let src = vec![0u8; 16];
        let mut dst = vec![0u8; 16];
        assert!(!copy_rows(&src, 16, &mut dst, 16, 4, 2));
    }

    #[test]
    fn accepts_stride_larger_than_width() {
        let src = vec![0xABu8; 20 * 4];
        let mut dst = vec![0u8; 16 * 4];
        assert!(copy_rows(&src, 20, &mut dst, 16, 4, 4));
    }
}
