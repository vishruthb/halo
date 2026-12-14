//! C ABI for scoring plans from other languages (include/cocsim.h states the contract; the Inkling trainer loads it
//! with ctypes). Every call is self-contained: the caller passes the export's path, the base and the plan as JSON, and
//! a buffer for the JSON reply. Exports are parsed once per path and kept (reloaded when the file's size or time
//! changes), shared by all threads. Errors come back as `{"error": ...}` with a negative return; a panic is caught and
//! reported the same way, never unwound into the caller.
//!
//! - `cocsim_play`: what `cocsim --seed SEED` prints for the base and plan (battle::play_plan), without the timeline.
//! - `cocsim_scout`: the scouted base as the eval shows it to a policy (eval::observe, eval::layout_json).
//! - `cocsim_check`: the eval's verdict on a plan for a base (eval::parse_plan, eval::plan_problems, then scheduling).
//! - `cocsim_transform`, `cocsim_transform_plan`: a base or a plan under one of the grid's eight symmetries.
//! - `cocsim_refine`: a plan refined by local search on a base (plan::refine), as `cocplan refine` runs it.

use crate::battle::{play_plan, Battle, Plan};
use crate::data::GameData;
use crate::eval::{self, Sym};
use crate::layout::Layout;
use crate::plan::{self, DeployZone, RefineConfig};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

/// Version of the calls' contract (include/cocsim.h, COCSIM_ABI_VERSION).
pub const ABI_VERSION: u32 = 1;
/// Smallest reply buffer the calls write into: below it they return [`NO_BUFFER`] and write nothing.
pub const MIN_BUFFER: usize = 256;
/// Returned when `out` is null or shorter than [`MIN_BUFFER`].
pub const NO_BUFFER: i64 = -1;

// ---------------------------------------------------------------------------------------------------------------
// Exports, parsed once per path

/// A file's size and modification time: a cached export is reloaded when either changes.
type Stamp = (u64, Option<SystemTime>);

type Slot = Arc<Mutex<Option<(Stamp, Arc<GameData>)>>>;

fn slots() -> &'static Mutex<HashMap<PathBuf, Slot>> {
    static SLOTS: OnceLock<Mutex<HashMap<PathBuf, Slot>>> = OnceLock::new();
    SLOTS.get_or_init(Default::default)
}

/// The export at `path`, parsed on first use and kept. Calls for one path wait for a single parse; other paths
/// parse alongside. A failed parse is not kept, so a later call tries again.
pub fn cached_data(path: &Path) -> Result<Arc<GameData>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let stamp = (meta.len(), meta.modified().ok());
    let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let slot = slots().lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default().clone();
    let mut held = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((s, data)) = held.as_ref() {
        if *s == stamp {
            return Ok(data.clone());
        }
    }
    let data = Arc::new(GameData::load(path)?);
    *held = Some((stamp, data.clone()));
    Ok(data)
}

// ---------------------------------------------------------------------------------------------------------------
// The calls, in plain Rust (the tests call these too)

/// `cocsim_play`'s reply: the outcome and warnings `cocsim --seed SEED` reports.
pub fn play_reply(data: &GameData, layout_json: &str, plan_json: &str, seed: u64) -> Result<Value, String> {
    let layout: Layout = serde_json::from_str(layout_json).map_err(|e| format!("layout: {e}"))?;
    let plan: Plan = serde_json::from_str(plan_json).map_err(|e| format!("plan: {e}"))?;
    let (o, warnings) = play_plan(data, &layout, &plan, Some(seed))?;
    Ok(json!({ "stars": o.stars, "percent": o.percent, "ticks": o.ticks, "town_hall_destroyed": o.town_hall_destroyed,
               "warnings": warnings }))
}

/// `cocsim_scout`'s reply: the base as a policy sees it, its name kept.
pub fn scout_reply(data: &GameData, layout_json: &str) -> Result<Value, String> {
    let layout: Layout = serde_json::from_str(layout_json).map_err(|e| format!("layout: {e}"))?;
    Ok(eval::layout_json(&eval::observe(data, &layout), &layout.name))
}

/// `cocsim_check`'s reply: whether the eval would play the plan, every rule it breaks, and what the battle warns about
/// while reading the base and scheduling the plan.
pub fn check_reply(data: &GameData, layout_json: &str, plan_json: &str) -> Result<Value, String> {
    let layout: Layout = serde_json::from_str(layout_json).map_err(|e| format!("layout: {e}"))?;
    let mut battle = Battle::new(data, &layout)?;
    let (problems, warnings) = match eval::parse_plan(plan_json) {
        Err(e) => (vec![e], Vec::new()),
        Ok((plan, _)) => {
            let zone = DeployZone::new(data, &eval::observe(data, &layout));
            let mut problems = eval::plan_problems(data, &plan, None, &zone);
            if let Err(e) = battle.schedule(data, &plan) {
                problems.push(format!("plan rejected by the battle: {e}"));
            }
            (problems, std::mem::take(&mut battle.warnings))
        }
    };
    Ok(json!({ "valid": problems.is_empty(), "problems": problems, "warnings": warnings }))
}

/// `cocsim_transform`'s reply: the base under symmetry `sym` (0..8), every field kept.
pub fn transform_reply(data: &GameData, layout_json: &str, sym: u32) -> Result<Value, String> {
    let layout: Layout = serde_json::from_str(layout_json).map_err(|e| format!("layout: {e}"))?;
    let sym = Sym::new(u8::try_from(sym).unwrap_or(u8::MAX))?;
    serde_json::to_value(layout.transformed(data, sym)).map_err(|e| e.to_string())
}

/// `cocsim_transform_plan`'s reply: the plan under symmetry `sym` (0..8), as the battle reads it.
pub fn transform_plan_reply(plan_json: &str, sym: u32) -> Result<Value, String> {
    let plan: Plan = serde_json::from_str(plan_json).map_err(|e| format!("plan: {e}"))?;
    let sym = Sym::new(u8::try_from(sym).unwrap_or(u8::MAX))?;
    serde_json::to_value(sym.plan(&plan)).map_err(|e| e.to_string())
}

/// `cocsim_refine`'s reply: plan::refine of `plan_json` on the full base `layout_json`, turned by the options' "sym"
/// (0..8, default 0) first; the other options are RefineConfig's fields (budget, seeds, batch, seed, threads; threads
/// defaults to 1 here). The reply is plan::Refined: the refined plan in the given plan's shape, the rewards before and
/// after, the kept moves and every changed field.
pub fn refine_reply(data: &GameData, layout_json: &str, plan_json: &str, options_json: &str) -> Result<Value, String> {
    let mut layout: Layout = serde_json::from_str(layout_json).map_err(|e| format!("layout: {e}"))?;
    let plan: Value = serde_json::from_str(plan_json).map_err(|e| format!("plan: {e}"))?;
    let options: Value =
        if options_json.trim().is_empty() { json!({}) } else { serde_json::from_str(options_json).map_err(|e| format!("options: {e}"))? };
    let mut fields = options.as_object().cloned().ok_or("options: not a JSON object")?;
    if let Some(sym) = fields.remove("sym") {
        let k = sym.as_u64().and_then(|k| u8::try_from(k).ok()).ok_or(format!("options: sym {sym} is not in 0..8"))?;
        layout = layout.transformed(data, Sym::new(k)?);
    }
    fields.entry("threads").or_insert(json!(1));
    let cfg: RefineConfig = serde_json::from_value(Value::Object(fields)).map_err(|e| format!("options: {e}"))?;
    serde_json::to_value(plan::refine(data, &layout, &plan, &cfg)?).map_err(|e| e.to_string())
}

/// `cocsim_version`'s text.
pub fn version_json() -> String {
    json!({ "abi": ABI_VERSION, "version": env!("CARGO_PKG_VERSION"), "commit": option_env!("COCSIM_COMMIT").unwrap_or("unknown") }).to_string()
}

// ---------------------------------------------------------------------------------------------------------------
// The boundary

/// A NUL-terminated UTF-8 argument.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated string.
unsafe fn text<'a>(p: *const c_char, what: &str) -> Result<&'a str, String> {
    if p.is_null() {
        return Err(format!("{what} is a null pointer"));
    }
    CStr::from_ptr(p).to_str().map_err(|e| format!("{what} is not UTF-8: {e}"))
}

/// `{"error": message}` and any extra fields, fitted to `room` bytes by cutting the message short ("...").
fn error_json(message: &str, extra: &[(&str, Value)], room: usize) -> String {
    let make = |m: &str| {
        let mut v = json!({ "error": m });
        for (k, x) in extra {
            v[*k] = x.clone();
        }
        v.to_string()
    };
    let mut s = make(message);
    let mut cut = message.len();
    while s.len() > room && cut > 0 {
        cut = cut.saturating_sub(s.len() - room);
        while !message.is_char_boundary(cut) {
            cut -= 1;
        }
        s = make(&format!("{}...", &message[..cut]));
    }
    s
}

/// Writes the reply (or the error) into the caller's buffer and returns the length, negative for an error.
///
/// # Safety
/// `out` must be null or valid for `len` bytes.
unsafe fn reply(result: std::thread::Result<Result<Value, String>>, out: *mut c_char, len: usize) -> i64 {
    if out.is_null() || len < MIN_BUFFER {
        return NO_BUFFER;
    }
    let (text, ok) = match result {
        Ok(Ok(v)) => {
            let s = v.to_string();
            if s.len() <= len {
                (s, true)
            } else {
                let needed = s.len() + 1;
                (error_json(&format!("the reply needs {needed} bytes and the buffer holds {len}"), &[("needed", json!(needed))], len), false)
            }
        }
        Ok(Err(e)) => (error_json(&e, &[], len), false),
        Err(panic) => {
            let what = panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default();
            (error_json(&format!("cocsim panicked: {what}"), &[], len), false)
        }
    };
    let n = text.len().min(len);
    std::ptr::copy_nonoverlapping(text.as_ptr() as *const c_char, out, n);
    if n < len {
        *out.add(n) = 0;
    }
    if ok {
        n as i64
    } else {
        -(n as i64)
    }
}

/// Runs `f` with the export at `data`, catching panics.
///
/// # Safety
/// `data` must be null or a NUL-terminated string.
unsafe fn with_data(data: *const c_char, f: impl FnOnce(&GameData) -> Result<Value, String>) -> std::thread::Result<Result<Value, String>> {
    catch_unwind(AssertUnwindSafe(|| {
        let path = text(data, "data_path")?;
        let data = cached_data(Path::new(path))?;
        f(&data)
    }))
}

/// The contract version and build, as a static NUL-terminated JSON object: {"abi", "version", "commit"}.
#[no_mangle]
pub extern "C" fn cocsim_version() -> *const c_char {
    static VERSION: OnceLock<std::ffi::CString> = OnceLock::new();
    VERSION.get_or_init(|| std::ffi::CString::new(version_json()).expect("JSON has no NUL")).as_ptr()
}

/// Plays `plan_json` on the full base `layout_json` under battle `seed`; see include/cocsim.h.
///
/// # Safety
/// String arguments must be null or NUL-terminated; `out` must be null or valid for `out_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn cocsim_play(
    data_path: *const c_char,
    layout_json: *const c_char,
    plan_json: *const c_char,
    seed: u64,
    out: *mut c_char,
    out_len: usize,
) -> i64 {
    let result = with_data(data_path, |d| play_reply(d, text(layout_json, "layout_json")?, text(plan_json, "plan_json")?, seed));
    reply(result, out, out_len)
}

/// The scouted view of `layout_json`; see include/cocsim.h.
///
/// # Safety
/// String arguments must be null or NUL-terminated; `out` must be null or valid for `out_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn cocsim_scout(data_path: *const c_char, layout_json: *const c_char, out: *mut c_char, out_len: usize) -> i64 {
    let result = with_data(data_path, |d| scout_reply(d, text(layout_json, "layout_json")?));
    reply(result, out, out_len)
}

/// The eval's verdict on `plan_json` for the base `layout_json`; see include/cocsim.h.
///
/// # Safety
/// String arguments must be null or NUL-terminated; `out` must be null or valid for `out_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn cocsim_check(
    data_path: *const c_char,
    layout_json: *const c_char,
    plan_json: *const c_char,
    out: *mut c_char,
    out_len: usize,
) -> i64 {
    let result = with_data(data_path, |d| check_reply(d, text(layout_json, "layout_json")?, text(plan_json, "plan_json")?));
    reply(result, out, out_len)
}

/// `layout_json` under symmetry `sym` (0..8); see include/cocsim.h.
///
/// # Safety
/// String arguments must be null or NUL-terminated; `out` must be null or valid for `out_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn cocsim_transform(data_path: *const c_char, layout_json: *const c_char, sym: u32, out: *mut c_char, out_len: usize) -> i64 {
    let result = with_data(data_path, |d| transform_reply(d, text(layout_json, "layout_json")?, sym));
    reply(result, out, out_len)
}

/// `plan_json` refined by local search on the base `layout_json`; see include/cocsim.h.
///
/// # Safety
/// String arguments must be null or NUL-terminated (a null `options_json` means the defaults); `out` must be null or
/// valid for `out_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn cocsim_refine(
    data_path: *const c_char,
    layout_json: *const c_char,
    plan_json: *const c_char,
    options_json: *const c_char,
    out: *mut c_char,
    out_len: usize,
) -> i64 {
    let result = with_data(data_path, |d| {
        let options = if options_json.is_null() { "" } else { text(options_json, "options_json")? };
        refine_reply(d, text(layout_json, "layout_json")?, text(plan_json, "plan_json")?, options)
    });
    reply(result, out, out_len)
}

/// `plan_json` under symmetry `sym` (0..8); see include/cocsim.h.
///
/// # Safety
/// `plan_json` must be null or NUL-terminated; `out` must be null or valid for `out_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn cocsim_transform_plan(plan_json: *const c_char, sym: u32, out: *mut c_char, out_len: usize) -> i64 {
    let result = catch_unwind(AssertUnwindSafe(|| transform_plan_reply(text(plan_json, "plan_json")?, sym)));
    reply(result, out, out_len)
}
