//! Job modules run by the browser's own WebAssembly (a page, decision 0754): the same
//! compiled module and the same host functions (`math`, `noise`, `env`) as natively, so a
//! job gives the same numbers on both sides. No unsafe code: everything goes through
//! `js-sys` (`WebAssembly.Module`, `Instance`, `Memory`, typed-array copies).
//!
//! Ownership: JavaScript objects cannot cross threads, but a [`crate::JobProgram`] must (it is
//! shared through a scene resource). So a [`Backend`] holds only a number, and the compiled
//! module, its imports object and its idle instances live in a table owned by the page's one
//! thread ([`PROGRAMS`]), keyed by that number. Dropping the backend removes its entry, and
//! the JavaScript garbage collector frees the objects.
//!
//! What differs from wasmtime: a call cannot be interrupted, so the time limit is not
//! enforced (a job that never ends stops the page, as a script loop does); WebAssembly.Module
//! compiles on the calling thread (job modules are a few kilobytes, far below the browsers'
//! limit for that).

use super::{JobTrap, Scalar, Stop, fbm2, math1, math2, noise2, noise3, to_int32_slow};
use crate::compile::{Compiled, MATH1, MATH2, ParamType};
use js_sys::{Array, Function, Object, Reflect, Uint8Array, WebAssembly};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// Kept for the shared time-limit arithmetic; a page enforces no limit.
pub(crate) const EPOCH_MS: u64 = 10;

/// A compiled module, its imports and its idle instances.
struct Program {
    module: WebAssembly::Module,
    imports: Object,
    slots: Vec<Slot>,
}

thread_local! {
    /// Every live program of the page, by [`Backend`] number.
    static PROGRAMS: RefCell<HashMap<u64, Program>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
    /// The trap the last `env.trap` call raised: the call throws to unwind the job, and the
    /// caller reads why from here.
    static TRAPPED: Cell<Option<JobTrap>> = const { Cell::new(None) };
}

fn js(e: JsValue) -> String {
    e.dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| e.as_string())
        .unwrap_or_else(|| "a JavaScript error".to_string())
}

fn set(target: &Object, key: &str, value: &JsValue) -> Result<(), String> {
    Reflect::set(target, &JsValue::from_str(key), value)
        .map(|_| ())
        .map_err(js)
}

/// The imports object: the same host functions the native linker offers. Each closure is
/// handed to the JavaScript garbage collector (`into_js_value`), which keeps it as long as
/// the imports object or an instance refers to it.
fn imports() -> Result<Object, String> {
    let env = Object::new();
    let trap = Closure::<dyn Fn(i32, i32, i32, i32) -> Result<(), JsValue>>::new(
        |kind: i32, line: i32, a: i32, b: i32| -> Result<(), JsValue> {
            TRAPPED.with(|t| t.set(Some(JobTrap { kind, line, a, b })));
            Err(JsValue::from_str("sproutyard job trap"))
        },
    );
    set(&env, "trap", &trap.into_js_value())?;
    let to_int32 = Closure::<dyn Fn(f64) -> i32>::new(to_int32_slow);
    set(&env, "to_int32", &to_int32.into_js_value())?;
    let math = Object::new();
    for n in MATH1 {
        let f = math1(n).ok_or_else(|| format!("no math function {n}"))?;
        set(&math, n, &Closure::<dyn Fn(f64) -> f64>::new(f).into_js_value())?;
    }
    for n in MATH2 {
        let f = math2(n).ok_or_else(|| format!("no math function {n}"))?;
        set(
            &math,
            n,
            &Closure::<dyn Fn(f64, f64) -> f64>::new(f).into_js_value(),
        )?;
    }
    let noise = Object::new();
    set(
        &noise,
        "noise2",
        &Closure::<dyn Fn(f64, f64, f64, f64) -> f64>::new(noise2).into_js_value(),
    )?;
    set(
        &noise,
        "noise3",
        &Closure::<dyn Fn(f64, f64, f64, f64, f64) -> f64>::new(noise3).into_js_value(),
    )?;
    set(
        &noise,
        "fbm2",
        &Closure::<dyn Fn(f64, f64, f64, f64, f64, f64, f64) -> f64>::new(fbm2).into_js_value(),
    )?;
    let all = Object::new();
    set(&all, "env", &env)?;
    set(&all, "math", &math)?;
    set(&all, "noise", &noise)?;
    Ok(all)
}

/// A compiled module in the page's table.
pub(crate) struct Backend {
    id: u64,
}

impl Backend {
    pub(crate) fn new(compiled: &Compiled) -> Result<Self, String> {
        let bytes = Uint8Array::from(compiled.wasm.as_slice());
        let module = WebAssembly::Module::new(&bytes).map_err(js)?;
        let program = Program {
            module,
            imports: imports()?,
            slots: Vec::new(),
        };
        let id = NEXT.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        PROGRAMS.with(|p| p.borrow_mut().insert(id, program));
        Ok(Self { id })
    }

    /// An idle instance, or a new one.
    pub(crate) fn take(&self, _compiled: &Compiled) -> Result<Slot, String> {
        PROGRAMS.with(|p| {
            let mut programs = p.borrow_mut();
            let program = programs.get_mut(&self.id).ok_or("the job's module is gone")?;
            if let Some(slot) = program.slots.pop() {
                return Ok(slot);
            }
            let instance = WebAssembly::Instance::new(&program.module, &program.imports).map_err(js)?;
            let exports = instance.exports();
            let memory: WebAssembly::Memory = Reflect::get(&exports, &JsValue::from_str("memory"))
                .map_err(js)?
                .dyn_into()
                .map_err(|_| "no memory export".to_string())?;
            Ok(Slot {
                exports,
                memory,
                shared_run: 0,
            })
        })
    }

    /// Puts an instance whose last call returned back in the pool.
    pub(crate) fn give(&self, slot: Slot) {
        PROGRAMS.with(|p| {
            if let Some(program) = p.borrow_mut().get_mut(&self.id) {
                program.slots.push(slot);
            }
        });
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        // `try_with`: at the end of the thread the table may already be gone.
        let _ = PROGRAMS.try_with(|p| p.borrow_mut().remove(&self.id));
    }
}

/// One instance: its exports and memory.
pub(crate) struct Slot {
    exports: Object,
    memory: WebAssembly::Memory,
    /// The run whose whole (`*All`) arrays are already in this instance's memory.
    pub(crate) shared_run: u64,
}

impl Slot {
    /// The memory's bytes as a view; taken anew after every grow (growing detaches the old
    /// buffer).
    fn view(&self, off: usize, len: usize) -> Result<Uint8Array, String> {
        let off = u32::try_from(off).map_err(|_| "job memory offset past 4 GiB")?;
        let len = u32::try_from(len).map_err(|_| "job memory copy past 4 GiB")?;
        let buffer = self.memory.buffer();
        let size = buffer
            .dyn_ref::<js_sys::ArrayBuffer>()
            .map_or(0, js_sys::ArrayBuffer::byte_length);
        if u64::from(off) + u64::from(len) > u64::from(size) {
            return Err("a copy into job memory is out of range".into());
        }
        Ok(Uint8Array::new_with_byte_offset_and_length(&buffer, off, len))
    }

    /// Grows memory to hold at least `bytes`.
    pub(crate) fn reserve(&mut self, bytes: usize) -> Result<(), String> {
        let buffer = self.memory.buffer();
        let have = buffer
            .dyn_ref::<js_sys::ArrayBuffer>()
            .map_or(0, |b| b.byte_length() as usize);
        if bytes <= have {
            return Ok(());
        }
        let pages = u32::try_from((bytes - have).div_ceil(65_536)).map_err(|_| "job memory past 4 GiB")?;
        // Through `apply`, which catches: `Memory.grow` throws when it cannot grow.
        let grow: Function = Reflect::get(&self.memory, &JsValue::from_str("grow"))
            .map_err(js)?
            .dyn_into()
            .map_err(|_| "Memory.grow is missing".to_string())?;
        grow.apply(&self.memory, &Array::of1(&JsValue::from(pages)))
            .map(|_| ())
            .map_err(js)
    }

    /// Copies `src` into memory at `off`.
    pub(crate) fn write(&mut self, off: usize, src: &[u8]) -> Result<(), String> {
        self.view(off, src.len())?.copy_from(src);
        Ok(())
    }

    /// Copies memory at `off` into `dst`.
    pub(crate) fn read(&self, off: usize, dst: &mut [u8]) -> Result<(), String> {
        self.view(off, dst.len())?.copy_to(dst);
        Ok(())
    }

    /// Calls the exported function `name`. A page cannot stop a running call, so `_limit_ms`
    /// is not enforced (see the module docs).
    pub(crate) fn call(
        &mut self,
        name: &str,
        params: &[Scalar],
        returns: ParamType,
        _limit_ms: Option<u64>,
    ) -> Result<Option<Scalar>, Stop> {
        let func: Function = Reflect::get(&self.exports, &JsValue::from_str(name))
            .map_err(|e| Stop::Other(js(e)))?
            .dyn_into()
            .map_err(|_| Stop::Other(format!("no export `{name}`")))?;
        let args = Array::new();
        for p in params {
            // A JavaScript number holds an i32 or an f64 exactly; WebAssembly converts it back
            // to the parameter's type.
            args.push(&JsValue::from_f64(match *p {
                Scalar::I32(v) => f64::from(v),
                Scalar::F64(v) => v,
            }));
        }
        TRAPPED.with(|t| t.set(None));
        let out = func
            .apply(&JsValue::UNDEFINED, &args)
            .map_err(|e| match TRAPPED.with(Cell::take) {
                Some(t) => Stop::Trap(t),
                None => Stop::Other(js(e)),
            })?;
        let number = out.as_f64();
        Ok(match (returns, number) {
            (ParamType::Number, Some(x)) => Some(Scalar::F64(x)),
            // The value came from an i32 result, so it converts back exactly.
            (ParamType::I32 | ParamType::Boolean, Some(x)) => Some(Scalar::I32(x as i32)),
            _ => None,
        })
    }
}
