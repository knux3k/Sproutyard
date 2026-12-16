//! Job modules run by wasmtime (every native build). Ownership: a [`Backend`] owns the
//! compiled module (`InstancePre`, shared by the process-wide engine) and a pool of idle
//! [`Slot`]s behind a mutex; a chunk call takes a slot out of the pool, so it alone touches
//! that instance's store and memory, and gives it back when the call returned.

use super::{JobTrap, Scalar, Stop, fbm2, math1, math2, noise2, noise3, to_int32_slow};
use crate::compile::{Compiled, MATH1, MATH2, ParamType, Safety};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use wasmtime::{
    Caller, Config, Engine, Func, Inlining, InstancePre, Linker, Memory, Module, OptLevel, Store, Trap, Val,
};

/// How often the watchdog thread advances the engine's epoch.
pub(crate) const EPOCH_MS: u64 = 10;

/// The process-wide WebAssembly engines, one per [`Safety`] level (the time limit is an
/// engine setting). Functions are inlined; no threads, no relaxed SIMD. NaNs are made
/// canonical where they are stored (see the compiler), not after every operation.
/// Made once; a failure is kept and reported by every later call.
fn engine(safety: Safety) -> wasmtime::Result<&'static Engine> {
    static CHECKED: OnceLock<Result<Engine, String>> = OnceLock::new();
    static UNCHECKED: OnceLock<Result<Engine, String>> = OnceLock::new();
    let cell = if safety.checked() { &CHECKED } else { &UNCHECKED };
    let made = cell.get_or_init(|| {
        let mut config = Config::new();
        config.cranelift_opt_level(OptLevel::Speed);
        config.compiler_inlining(Inlining::Yes);
        config.relaxed_simd_deterministic(true);
        config.epoch_interruption(safety.checked());
        let engine = Engine::new(&config).map_err(|e| e.to_string())?;
        if safety.checked() {
            let ticker = engine.clone();
            std::thread::Builder::new()
                .name("sproutyard-jobts-watchdog".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(std::time::Duration::from_millis(EPOCH_MS));
                        ticker.increment_epoch();
                    }
                })
                .map_err(|e| format!("the job watchdog thread did not start: {e}"))?;
        }
        Ok(engine)
    });
    made.as_ref().map_err(|e| wasmtime::Error::msg(e.clone()))
}

fn linker(safety: Safety) -> wasmtime::Result<Linker<()>> {
    let mut l = Linker::new(engine(safety)?);
    l.func_wrap(
        "env",
        "trap",
        |_: Caller<'_, ()>, kind: i32, line: i32, a: i32, b: i32| -> wasmtime::Result<()> {
            Err(wasmtime::Error::new(JobTrap { kind, line, a, b }))
        },
    )?;
    l.func_wrap("env", "to_int32", to_int32_slow)?;
    for n in MATH1 {
        let f = math1(n).ok_or_else(|| wasmtime::Error::msg(format!("no math function {n}")))?;
        l.func_wrap("math", n, move |x: f64| f(x))?;
    }
    for n in MATH2 {
        let f = math2(n).ok_or_else(|| wasmtime::Error::msg(format!("no math function {n}")))?;
        l.func_wrap("math", n, move |x: f64, y: f64| f(x, y))?;
    }
    l.func_wrap("noise", "noise2", noise2)?;
    l.func_wrap("noise", "noise3", noise3)?;
    l.func_wrap("noise", "fbm2", fbm2)?;
    Ok(l)
}

/// A compiled module and its idle instances.
pub(crate) struct Backend {
    pre: InstancePre<()>,
    slots: Mutex<Vec<Slot>>,
}

impl Backend {
    pub(crate) fn new(compiled: &Compiled) -> Result<Self, String> {
        let safety = compiled.safety;
        let module = engine(safety)
            .and_then(|e| Module::new(e, &compiled.wasm))
            .map_err(|e| e.to_string())?;
        let pre = linker(safety)
            .and_then(|l| l.instantiate_pre(&module))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            pre,
            slots: Mutex::new(Vec::new()),
        })
    }

    /// An idle instance, or a new one.
    pub(crate) fn take(&self, compiled: &Compiled) -> Result<Slot, String> {
        // A poisoned pool still holds whole slots: only a push or pop was interrupted.
        if let Some(s) = self.slots.lock().unwrap_or_else(|p| p.into_inner()).pop() {
            return Ok(s);
        }
        let engine = engine(compiled.safety).map_err(|e| e.to_string())?;
        let mut store = Store::new(engine, ());
        if compiled.safety.checked() {
            store.epoch_deadline_trap();
        }
        let instance = self.pre.instantiate(&mut store).map_err(|e| e.to_string())?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or("no memory export")?;
        let mut funcs = HashMap::new();
        for f in compiled.functions.iter().filter(|f| f.exported) {
            if let Some(func) = instance.get_func(&mut store, &f.name) {
                funcs.insert(f.name.clone(), func);
            }
        }
        Ok(Slot {
            store,
            memory,
            funcs,
            shared_run: 0,
        })
    }

    /// Puts an instance whose last call returned back in the pool.
    pub(crate) fn give(&self, slot: Slot) {
        self.slots.lock().unwrap_or_else(|p| p.into_inner()).push(slot);
    }
}

/// One instance: its store, memory and exported functions.
pub(crate) struct Slot {
    store: Store<()>,
    memory: Memory,
    funcs: HashMap<String, Func>,
    /// The run whose whole (`*All`) arrays are already in this instance's memory.
    pub(crate) shared_run: u64,
}

impl Slot {
    /// Grows memory to hold at least `bytes`.
    pub(crate) fn reserve(&mut self, bytes: usize) -> Result<(), String> {
        let have = self.memory.data_size(&self.store);
        if bytes > have {
            let pages = (bytes - have).div_ceil(65_536) as u64;
            self.memory
                .grow(&mut self.store, pages)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Copies `src` into memory at `off` (inside what [`Slot::reserve`] made room for).
    pub(crate) fn write(&mut self, off: usize, src: &[u8]) -> Result<(), String> {
        let mem = self.memory.data_mut(&mut self.store);
        mem.get_mut(off..off + src.len())
            .ok_or("a copy into job memory is out of range")?
            .copy_from_slice(src);
        Ok(())
    }

    /// Copies memory at `off` into `dst`.
    pub(crate) fn read(&self, off: usize, dst: &mut [u8]) -> Result<(), String> {
        let mem = self.memory.data(&self.store);
        dst.copy_from_slice(
            mem.get(off..off + dst.len())
                .ok_or("a copy out of job memory is out of range")?,
        );
        Ok(())
    }

    /// Calls the exported function `name`; `limit_ms` stops it after that long.
    pub(crate) fn call(
        &mut self,
        name: &str,
        params: &[Scalar],
        returns: ParamType,
        limit_ms: Option<u64>,
    ) -> Result<Option<Scalar>, Stop> {
        let func = *self
            .funcs
            .get(name)
            .ok_or_else(|| Stop::Other(format!("no export `{name}`")))?;
        let params: Vec<Val> = params
            .iter()
            .map(|p| match *p {
                Scalar::I32(v) => Val::I32(v),
                Scalar::F64(v) => Val::F64(v.to_bits()),
            })
            .collect();
        let mut results = match returns {
            ParamType::Void => vec![],
            ParamType::Number => vec![Val::F64(0)],
            _ => vec![Val::I32(0)],
        };
        if let Some(ms) = limit_ms {
            self.store.set_epoch_deadline(ms.div_ceil(EPOCH_MS));
        }
        func.call(&mut self.store, &params, &mut results).map_err(|e| {
            if let Some(t) = e.downcast_ref::<JobTrap>() {
                Stop::Trap(*t)
            } else if let Some(Trap::Interrupt) = e.downcast_ref::<Trap>() {
                Stop::Timeout
            } else {
                Stop::Other(e.to_string())
            }
        })?;
        Ok(match results.first() {
            Some(Val::F64(bits)) => Some(Scalar::F64(f64::from_bits(*bits))),
            Some(Val::I32(v)) => Some(Scalar::I32(*v)),
            _ => None,
        })
    }
}
