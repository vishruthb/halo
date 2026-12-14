//! C ABI over [`env::VecEnv`] for the Python trainer (`python/cocsim_env.py` loads it with ctypes). Buffers are owned
//! by the caller, laid out as `cocsim_vec_spec` describes: per environment `obs_dim` floats, `mask_dim` bytes, one
//! reward, one done byte, env::INFO_LEN info floats and env::ACTION_LEN action integers. Functions return 0 on
//! success and -1 on failure (the message goes to stderr); a panic never crosses the boundary.

use crate::env::{VecConfig, VecEnv, ACTION_LEN, INFO_LEN};
use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Copy `text` into a caller's buffer of `len` bytes, NUL-terminated and cut to fit; returns the bytes `text` needs
/// (without the NUL).
///
/// # Safety
/// `out` must be valid for `len` bytes, or null.
unsafe fn write_text(text: &str, out: *mut c_char, len: usize) -> usize {
    if !out.is_null() && len > 0 {
        let n = text.len().min(len - 1);
        std::ptr::copy_nonoverlapping(text.as_ptr() as *const c_char, out, n);
        *out.add(n) = 0;
    }
    text.len()
}

/// A VecEnv from a JSON config (env::VecConfig), or null with the reason in `err`.
///
/// # Safety
/// `config` must be a NUL-terminated string; `err` must be valid for `err_len` bytes, or null.
#[no_mangle]
pub unsafe extern "C" fn cocsim_vec_new(config: *const c_char, err: *mut c_char, err_len: usize) -> *mut VecEnv {
    let made = catch_unwind(|| -> Result<VecEnv, String> {
        if config.is_null() {
            return Err("null config".into());
        }
        let text = CStr::from_ptr(config).to_str().map_err(|e| e.to_string())?;
        let cfg: VecConfig = serde_json::from_str(text).map_err(|e| format!("config: {e}"))?;
        VecEnv::from_config(&cfg)
    });
    match made {
        Ok(Ok(v)) => Box::into_raw(Box::new(v)),
        Ok(Err(e)) => {
            write_text(&e, err, err_len);
            std::ptr::null_mut()
        }
        Err(_) => {
            write_text("panic while building the environments", err, err_len);
            std::ptr::null_mut()
        }
    }
}

/// Free a VecEnv (its worker threads stop).
///
/// # Safety
/// `v` must come from cocsim_vec_new and not be used afterwards; null is ignored.
#[no_mangle]
pub unsafe extern "C" fn cocsim_vec_free(v: *mut VecEnv) {
    if !v.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(v))));
    }
}

/// The buffer layout, action vocabulary and config as JSON into `out`; returns the length the JSON needs, so a
/// caller can retry with a larger buffer.
///
/// # Safety
/// `v` must be a live VecEnv; `out` valid for `len` bytes, or null.
#[no_mangle]
pub unsafe extern "C" fn cocsim_vec_spec(v: *const VecEnv, out: *mut c_char, len: usize) -> usize {
    let Some(v) = v.as_ref() else { return 0 };
    let mut spec = v.shared().spec_json();
    spec["envs"] = v.envs.into();
    spec["action_len"] = ACTION_LEN.into();
    spec["info_len"] = INFO_LEN.into();
    write_text(&spec.to_string(), out, len)
}

fn report(r: std::thread::Result<Result<(), String>>) -> i32 {
    match r {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            eprintln!("cocsim: {e}");
            -1
        }
        Err(_) => {
            eprintln!("cocsim: panic in the environment");
            -1
        }
    }
}

/// Reset every environment: writes `obs` (envs * obs_dim) and `mask` (envs * mask_dim).
///
/// # Safety
/// `v` must be a live VecEnv and the buffers valid for those sizes.
#[no_mangle]
pub unsafe extern "C" fn cocsim_vec_reset(v: *mut VecEnv, obs: *mut f32, mask: *mut u8) -> i32 {
    let Some(v) = v.as_mut() else { return -1 };
    let (n, l) = (v.envs, v.shared().layout.clone());
    if obs.is_null() || mask.is_null() {
        return -1;
    }
    let obs = std::slice::from_raw_parts_mut(obs, n * l.obs_dim);
    let mask = std::slice::from_raw_parts_mut(mask, n * l.mask_dim);
    report(catch_unwind(AssertUnwindSafe(|| v.reset(obs, mask))))
}

/// Step every environment with `actions` (envs * ACTION_LEN), auto-resetting finished ones; writes `obs`, `mask`,
/// `reward` (envs), `done` (envs) and `info` (envs * INFO_LEN, the finished episode's summary where done).
///
/// # Safety
/// `v` must be a live VecEnv and every buffer valid for its size.
#[no_mangle]
pub unsafe extern "C" fn cocsim_vec_step(
    v: *mut VecEnv,
    actions: *const i32,
    obs: *mut f32,
    mask: *mut u8,
    reward: *mut f32,
    done: *mut u8,
    info: *mut f32,
) -> i32 {
    let Some(v) = v.as_mut() else { return -1 };
    if [actions.is_null(), obs.is_null(), mask.is_null(), reward.is_null(), done.is_null(), info.is_null()].contains(&true) {
        return -1;
    }
    let (n, l) = (v.envs, v.shared().layout.clone());
    let actions = std::slice::from_raw_parts(actions, n * ACTION_LEN);
    let obs = std::slice::from_raw_parts_mut(obs, n * l.obs_dim);
    let mask = std::slice::from_raw_parts_mut(mask, n * l.mask_dim);
    let reward = std::slice::from_raw_parts_mut(reward, n);
    let done = std::slice::from_raw_parts_mut(done, n);
    let info = std::slice::from_raw_parts_mut(info, n * INFO_LEN);
    report(catch_unwind(AssertUnwindSafe(|| v.step(actions, obs, mask, reward, done, info))))
}
