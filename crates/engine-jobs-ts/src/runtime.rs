//! Running compiled job files: wasmtime instances, one per worker in use, fed chunk by chunk
//! through `engine-jobs` (decision 0024 rules: chunks come from the data, results come
//! back in chunk order).

use crate::compile::{
    self, Compiled, Elem, FunctionInfo, MATH1, MATH2, ParamType, Safety, SourceFile, codes, trap,
};
use crate::imports::Project;
use engine_core::Diagnostic;
use engine_core::noise;
use engine_jobs::Jobs;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use wasmtime::{
    Caller, Config, Engine, Func, Inlining, InstancePre, Linker, Memory, Module, OptLevel, Store, Trap, Val,
};

/// How often the watchdog thread advances the engine's epoch.
const EPOCH_MS: u64 = 10;
/// Default time limit of one chunk call, in milliseconds.
pub const DEFAULT_TIME_LIMIT_MS: u64 = 5_000;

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

/// Why a job stopped (raised by the `trap` import).
#[derive(Debug)]
struct JobTrap {
    kind: i32,
    line: i32,
    a: i32,
    b: i32,
}

impl std::fmt::Display for JobTrap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "job trap {} at line {}", self.kind, self.line)
    }
}
impl std::error::Error for JobTrap {}

/// `Math.pow` with the special cases JavaScript defines and C's `pow` does not (same as the
/// script runtime, so compiled and interpreted jobs agree).
fn js_pow(x: f64, y: f64) -> f64 {
    if y.is_nan() || ((x == 1.0 || x == -1.0) && y.is_infinite()) {
        return f64::NAN;
    }
    libm::pow(x, y)
}

/// JavaScript ToInt32 for values outside the fast path (|x| >= 2^63, infinities, NaN).
fn to_int32_slow(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    let m = libm::fmod(libm::trunc(x), 4_294_967_296.0);
    let m = if m < 0.0 { m + 4_294_967_296.0 } else { m };
    (m as u32) as i32
}

fn math1(name: &str) -> fn(f64) -> f64 {
    match name {
        "sin" => libm::sin,
        "cos" => libm::cos,
        "tan" => libm::tan,
        "asin" => libm::asin,
        "acos" => libm::acos,
        "atan" => libm::atan,
        "sinh" => libm::sinh,
        "cosh" => libm::cosh,
        "tanh" => libm::tanh,
        "asinh" => libm::asinh,
        "acosh" => libm::acosh,
        "atanh" => libm::atanh,
        "exp" => libm::exp,
        "expm1" => libm::expm1,
        "log" => libm::log,
        "log1p" => libm::log1p,
        "log2" => libm::log2,
        "log10" => libm::log10,
        "cbrt" => libm::cbrt,
        other => unreachable!("unknown math function {other}"),
    }
}

fn math2(name: &str) -> fn(f64, f64) -> f64 {
    match name {
        "atan2" => libm::atan2,
        "pow" => js_pow,
        "fmod" => libm::fmod,
        "hypot" => libm::hypot,
        other => unreachable!("unknown math function {other}"),
    }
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
        let f = math1(n);
        l.func_wrap("math", n, move |x: f64| f(x))?;
    }
    for n in MATH2 {
        let f = math2(n);
        l.func_wrap("math", n, move |x: f64, y: f64| f(x, y))?;
    }
    // Noise (decision 0353): the same functions scripts call, so results are bit-equal.
    l.func_wrap("noise", "noise2", |x: f64, y: f64, seed: f64, kind: f64| {
        noise::noise2(noise::Kind::from_number(kind), noise::seed_of(seed), x, y)
    })?;
    l.func_wrap(
        "noise",
        "noise3",
        |x: f64, y: f64, z: f64, seed: f64, kind: f64| {
            noise::noise3(noise::Kind::from_number(kind), noise::seed_of(seed), x, y, z)
        },
    )?;
    l.func_wrap(
        "noise",
        "fbm2",
        |x: f64, y: f64, seed: f64, kind: f64, octaves: f64, lacunarity: f64, gain: f64| {
            noise::fbm2(
                noise::Kind::from_number(kind),
                noise::seed_of(seed),
                x,
                y,
                octaves,
                lacunarity,
                gain,
            )
        },
    )?;
    Ok(l)
}

/// One argument of [`JobProgram::run`]. Order and kinds follow the function's parameters.
///
/// - Chunked arrays (`F32`, `F64`, `I32` and the `*In` forms) must all have the run's
///   length; each chunk call sees only its own piece, starting at index 0. The mutable forms
///   are copied back after the call; the `In` forms are read only.
/// - `*All` arrays are passed whole to every chunk, read only (lookup tables, neighbours).
/// - `ChunkStart` fills an `i32` parameter with the index of the chunk's first element.
#[derive(Debug)]
pub enum Arg<'a> {
    F32(&'a mut [f32]),
    F64(&'a mut [f64]),
    I32(&'a mut [i32]),
    F32In(&'a [f32]),
    F64In(&'a [f64]),
    I32In(&'a [i32]),
    F32All(&'a [f32]),
    F64All(&'a [f64]),
    I32All(&'a [i32]),
    Number(f64),
    Int(i32),
    Bool(bool),
    ChunkStart,
}

impl Arg<'_> {
    fn describe(&self) -> &'static str {
        match self {
            Arg::F32(_) | Arg::F32In(_) | Arg::F32All(_) => "Float32Array",
            Arg::F64(_) | Arg::F64In(_) | Arg::F64All(_) => "Float64Array",
            Arg::I32(_) | Arg::I32In(_) | Arg::I32All(_) => "Int32Array",
            Arg::Number(_) => "number",
            Arg::Int(_) | Arg::ChunkStart => "i32",
            Arg::Bool(_) => "boolean",
        }
    }
}

/// A read-only array argument, borrowed from the caller for the whole run.
#[derive(Clone, Copy)]
enum Data<'a> {
    F32(&'a [f32]),
    F64(&'a [f64]),
    I32(&'a [i32]),
}

impl<'a> Data<'a> {
    fn len(self) -> usize {
        match self {
            Data::F32(s) => s.len(),
            Data::F64(s) => s.len(),
            Data::I32(s) => s.len(),
        }
    }

    fn elem(self) -> Elem {
        match self {
            Data::F32(_) => Elem::F32,
            Data::F64(_) => Elem::F64,
            Data::I32(_) => Elem::I32,
        }
    }

    fn slice(self, r: std::ops::Range<usize>) -> Data<'a> {
        match self {
            Data::F32(s) => Data::F32(&s[r]),
            Data::F64(s) => Data::F64(&s[r]),
            Data::I32(s) => Data::I32(&s[r]),
        }
    }

    /// The elements as bytes in memory order. WebAssembly memory is little-endian, and so is
    /// every target the engine builds for (x86-64, ARM64), so these are the bytes job memory
    /// holds.
    fn bytes(self) -> &'a [u8] {
        match self {
            Data::F32(s) => bytemuck::cast_slice(s),
            Data::F64(s) => bytemuck::cast_slice(s),
            Data::I32(s) => bytemuck::cast_slice(s),
        }
    }
}

/// One chunk's part of a writable array: the only reference to those elements.
enum Piece<'a> {
    F32(&'a mut [f32]),
    F64(&'a mut [f64]),
    I32(&'a mut [i32]),
}

impl Piece<'_> {
    fn data(&self) -> Data<'_> {
        match self {
            Piece::F32(s) => Data::F32(s),
            Piece::F64(s) => Data::F64(s),
            Piece::I32(s) => Data::I32(s),
        }
    }

    /// The elements as writable bytes (see [`Data::bytes`] for the byte order).
    fn bytes_mut(&mut self) -> &mut [u8] {
        match self {
            Piece::F32(s) => bytemuck::cast_slice_mut(s),
            Piece::F64(s) => bytemuck::cast_slice_mut(s),
            Piece::I32(s) => bytemuck::cast_slice_mut(s),
        }
    }
}

/// Splits a writable array into one piece per chunk, each behind its own lock.
fn pieces<'a, T>(
    data: &'a mut [T],
    chunk: usize,
    wrap: fn(&'a mut [T]) -> Piece<'a>,
) -> Vec<Mutex<Option<Piece<'a>>>> {
    data.chunks_mut(chunk)
        .map(|c| Mutex::new(Some(wrap(c))))
        .collect()
}

/// An argument as the chunk calls see it. Chunk calls run on any worker at once, so a
/// writable array is split up front into one piece per chunk (chunk `i` covers elements
/// `i * chunk ..`), each in its own `Mutex<Option<..>>`: the call for chunk `i` takes piece
/// `i` out, so every element has exactly one writer and the compiler can check it. The locks
/// are never contended (one taker each).
enum Planned<'a> {
    /// Read-only array cut to each call's chunk.
    ChunkedIn(Data<'a>),
    /// Writable array, one piece per chunk.
    ChunkedOut {
        elem: Elem,
        pieces: Vec<Mutex<Option<Piece<'a>>>>,
    },
    /// Read-only array every call sees whole.
    All(Data<'a>),
    Scalar(Val),
    ChunkStart,
}

impl Planned<'_> {
    /// Element type of a chunked array (in or out).
    fn chunk_elem(&self) -> Option<Elem> {
        match self {
            Planned::ChunkedIn(d) => Some(d.elem()),
            Planned::ChunkedOut { elem, .. } => Some(*elem),
            _ => None,
        }
    }
}

struct Slot {
    store: Store<()>,
    memory: Memory,
    funcs: HashMap<String, Func>,
    /// The run whose whole (`*All`) arrays are already in this instance's memory.
    shared_run: u64,
}

/// A compiled job file, ready to run. Cheap to share between threads (`Arc<JobProgram>`).
pub struct JobProgram {
    compiled: Compiled,
    pre: InstancePre<()>,
    slots: Mutex<Vec<Slot>>,
    runs: AtomicU64,
    time_limit_ms: AtomicU64,
}

impl std::fmt::Debug for JobProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobProgram")
            .field("file", &self.compiled.file)
            .finish()
    }
}

fn internal(file: &str, e: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::error(
        codes::INTERNAL,
        format!("the WebAssembly runtime refused the job: {e}"),
    )
    .file(file)
    .fix("this is an engine bug; report it with the job file")
}

const ALIGN: usize = 16;

fn align(n: usize) -> usize {
    n.div_ceil(ALIGN) * ALIGN
}

impl JobProgram {
    /// Compiles job TypeScript with safety checks. Errors carry the file, line, column and
    /// a fix.
    pub fn compile(source: &str, file: &str) -> Result<Self, Vec<Diagnostic>> {
        Self::compile_with(source, file, Safety::Checked)
    }

    /// [`JobProgram::compile`] with a choice of [`Safety`]. The job is compiled from text
    /// alone: a value import fails with `script.import_missing` ([`JobProgram::compile_in`]
    /// reads imported files).
    pub fn compile_with(source: &str, file: &str, safety: Safety) -> Result<Self, Vec<Diagnostic>> {
        let compiled = compile::compile_with(source, file, safety)?;
        Self::from_compiled(compiled).map_err(|d| vec![d])
    }

    /// Compiles the job `file` (its path from the project's scene folder) with every file it
    /// imports, read through the game's file layer (decision 0369).
    pub fn compile_in(
        source: &str,
        file: &str,
        safety: Safety,
        project: &Project,
    ) -> Result<Self, Vec<Diagnostic>> {
        let compiled = compile::compile_in(source, file, safety, project)?;
        Self::from_compiled(compiled).map_err(|d| vec![d])
    }

    /// Every file the job imports, with the text it was compiled from.
    pub fn imported(&self) -> &[SourceFile] {
        &self.compiled.imported
    }

    /// The safety level the program was compiled with.
    pub fn safety(&self) -> Safety {
        self.compiled.safety
    }

    /// Reads and compiles a job file.
    pub fn load(path: &std::path::Path) -> Result<Self, Vec<Diagnostic>> {
        let file = path.to_string_lossy().replace('\\', "/");
        let source = engine_host::files::read_to_string(path).map_err(|e| {
            vec![
                Diagnostic::error(codes::READ, format!("cannot read the job file: {e}"))
                    .file(&file)
                    .fix("check the path (relative to the scene or the working directory)"),
            ]
        })?;
        let dir = path.parent().unwrap_or(std::path::Path::new(""));
        let project = Project::find(dir);
        let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        let compiled = compile::compile_job(
            &source,
            &file,
            &project.entry_name(&name),
            Safety::Checked,
            &project,
        )?;
        Self::from_compiled(compiled).map_err(|d| vec![d])
    }

    fn from_compiled(compiled: Compiled) -> Result<Self, Diagnostic> {
        let file = compiled.file.clone();
        let safety = compiled.safety;
        let module = engine(safety)
            .and_then(|e| Module::new(e, &compiled.wasm))
            .map_err(|e| internal(&file, e))?;
        let pre = linker(safety)
            .and_then(|l| l.instantiate_pre(&module))
            .map_err(|e| internal(&file, e))?;
        Ok(Self {
            compiled,
            pre,
            slots: Mutex::new(Vec::new()),
            runs: AtomicU64::new(0),
            time_limit_ms: AtomicU64::new(DEFAULT_TIME_LIMIT_MS),
        })
    }

    /// The file name the program was compiled from.
    pub fn file(&self) -> &str {
        &self.compiled.file
    }

    /// Every function of the file (exported ones can be run).
    pub fn functions(&self) -> &[FunctionInfo] {
        &self.compiled.functions
    }

    /// The compiled WebAssembly module.
    pub fn wasm(&self) -> &[u8] {
        &self.compiled.wasm
    }

    /// Sets how long one chunk call may run before it is stopped with `jobts.timeout`.
    pub fn set_time_limit_ms(&self, ms: u64) {
        self.time_limit_ms.store(ms.max(EPOCH_MS), Ordering::Relaxed);
    }

    /// The exported function `name`, or a `jobts.no_function` diagnostic listing the
    /// exported ones.
    pub fn exported(&self, name: &str) -> Result<&FunctionInfo, Diagnostic> {
        self.compiled
            .functions
            .iter()
            .find(|f| f.name == name && f.exported)
            .ok_or_else(|| {
                let names: Vec<&str> = self
                    .compiled
                    .functions
                    .iter()
                    .filter(|f| f.exported)
                    .map(|f| f.name.as_str())
                    .collect();
                Diagnostic::error(
                    codes::NO_FUNCTION,
                    format!("`{name}` is not an exported function of the job file"),
                )
                .file(self.file())
                .fix(format!(
                    "exported functions: {}; add `export` in front of the function",
                    names.join(", ")
                ))
            })
    }

    fn plan<'a>(
        &self,
        info: &FunctionInfo,
        len: usize,
        chunk: usize,
        args: &'a mut [Arg],
    ) -> Result<Vec<Planned<'a>>, Diagnostic> {
        let args_err = |m: String| {
            Diagnostic::error(codes::ARGS, m).file(self.file()).fix(format!(
                "`{}` takes ({})",
                info.name,
                signature(info)
            ))
        };
        if args.len() != info.params.len() {
            return Err(args_err(format!(
                "`{}` takes {} arguments, {} given",
                info.name,
                info.params.len(),
                args.len()
            )));
        }
        let mut plan = Vec::with_capacity(args.len());
        for (arg, (pname, p)) in args.iter_mut().zip(&info.params) {
            let check = |n: usize| {
                if n == len {
                    Ok(())
                } else {
                    Err(args_err(format!(
                        "array `{pname}` has {n} elements but the run covers {len}"
                    )))
                }
            };
            let planned = match (arg, p) {
                (Arg::F32(s), ParamType::Array(Elem::F32)) => {
                    check(s.len())?;
                    Planned::ChunkedOut {
                        elem: Elem::F32,
                        pieces: pieces(s, chunk, Piece::F32),
                    }
                }
                (Arg::F64(s), ParamType::Array(Elem::F64)) => {
                    check(s.len())?;
                    Planned::ChunkedOut {
                        elem: Elem::F64,
                        pieces: pieces(s, chunk, Piece::F64),
                    }
                }
                (Arg::I32(s), ParamType::Array(Elem::I32)) => {
                    check(s.len())?;
                    Planned::ChunkedOut {
                        elem: Elem::I32,
                        pieces: pieces(s, chunk, Piece::I32),
                    }
                }
                (Arg::F32In(s), ParamType::Array(Elem::F32)) => {
                    check(s.len())?;
                    Planned::ChunkedIn(Data::F32(s))
                }
                (Arg::F64In(s), ParamType::Array(Elem::F64)) => {
                    check(s.len())?;
                    Planned::ChunkedIn(Data::F64(s))
                }
                (Arg::I32In(s), ParamType::Array(Elem::I32)) => {
                    check(s.len())?;
                    Planned::ChunkedIn(Data::I32(s))
                }
                (Arg::F32All(s), ParamType::Array(Elem::F32)) => Planned::All(Data::F32(s)),
                (Arg::F64All(s), ParamType::Array(Elem::F64)) => Planned::All(Data::F64(s)),
                (Arg::I32All(s), ParamType::Array(Elem::I32)) => Planned::All(Data::I32(s)),
                (Arg::Number(v), ParamType::Number) => Planned::Scalar(Val::F64(v.to_bits())),
                (Arg::Int(v), ParamType::I32) => Planned::Scalar(Val::I32(*v)),
                (Arg::Bool(v), ParamType::Boolean) => Planned::Scalar(Val::I32(*v as i32)),
                (Arg::ChunkStart, ParamType::I32) => Planned::ChunkStart,
                (a, p) => {
                    return Err(args_err(format!(
                        "parameter `{pname}` is {} but a {} was given",
                        p.ts_name(),
                        a.describe()
                    )));
                }
            };
            plan.push(planned);
        }
        Ok(plan)
    }

    /// Runs the exported function `name` over `len` elements in chunks of `chunk`, spread over
    /// the workers of `jobs`. Returns one value per chunk, in chunk order, when the function
    /// returns a value (fold them in order for a deterministic reduction); otherwise empty.
    ///
    /// Results never depend on the number of threads: chunk boundaries come from `len` and
    /// `chunk` only, each call sees only its own chunk, and WebAssembly arithmetic is exactly
    /// specified (NaNs are canonicalized).
    pub fn run(
        &self,
        jobs: &Jobs,
        name: &str,
        len: usize,
        chunk: usize,
        args: &mut [Arg],
    ) -> Result<Vec<f64>, Diagnostic> {
        let info = self.exported(name)?;
        let chunk = chunk.max(1);
        let plan = self.plan(info, len, chunk, args)?;
        if len > i32::MAX as usize {
            return Err(
                Diagnostic::error(codes::ARGS, "a run covers at most 2^31 - 1 elements").file(self.file()),
            );
        }
        let run_id = self.runs.fetch_add(1, Ordering::Relaxed) + 1;
        let results = jobs.map_chunks(len, chunk, |range| {
            self.call_chunk(info, &plan, run_id, range.start / chunk, range)
        });
        let mut out = Vec::new();
        for r in results {
            if let Some(v) = r? {
                out.push(v);
            }
        }
        Ok(out)
    }

    /// Like [`JobProgram::run`] for a function that returns a number: the per-chunk values
    /// added up in chunk order.
    pub fn run_sum(
        &self,
        jobs: &Jobs,
        name: &str,
        len: usize,
        chunk: usize,
        args: &mut [Arg],
    ) -> Result<f64, Diagnostic> {
        Ok(self
            .run(jobs, name, len, chunk, args)?
            .iter()
            .fold(0.0, |a, b| a + b))
    }

    /// Calls the function once on the whole data (one chunk), on the calling thread.
    pub fn call(&self, name: &str, len: usize, args: &mut [Arg]) -> Result<Option<f64>, Diagnostic> {
        let r = self.run(&Jobs::inline(), name, len, len.max(1), args)?;
        Ok(r.first().copied())
    }

    fn take_slot(&self) -> Result<Slot, Diagnostic> {
        if let Some(s) = self.slots.lock().unwrap_or_else(|p| p.into_inner()).pop() {
            return Ok(s);
        }
        let engine = engine(self.compiled.safety).map_err(|e| internal(&self.compiled.file, e))?;
        let mut store = Store::new(engine, ());
        if self.compiled.safety.checked() {
            store.epoch_deadline_trap();
        }
        let instance = self
            .pre
            .instantiate(&mut store)
            .map_err(|e| internal(self.file(), e))?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| internal(self.file(), "no memory export"))?;
        let mut funcs = HashMap::new();
        for f in self.compiled.functions.iter().filter(|f| f.exported) {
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

    fn call_chunk(
        &self,
        info: &FunctionInfo,
        plan: &[Planned],
        run_id: u64,
        index: usize,
        range: std::ops::Range<usize>,
    ) -> Result<Option<f64>, Diagnostic> {
        let mut slot = self.take_slot()?;
        let result = self.call_in(&mut slot, info, plan, run_id, index, range);
        // A slot whose call trapped is dropped (its state is unknown); others go back.
        if result.is_ok() {
            // A poisoned pool still holds whole slots: only a push or pop was interrupted.
            self.slots.lock().unwrap_or_else(|p| p.into_inner()).push(slot);
        }
        result
    }

    fn call_in(
        &self,
        slot: &mut Slot,
        info: &FunctionInfo,
        plan: &[Planned],
        run_id: u64,
        index: usize,
        range: std::ops::Range<usize>,
    ) -> Result<Option<f64>, Diagnostic> {
        let n = range.len();
        // This call's pieces of the writable arrays, in argument order; nobody else has them.
        let mut mine: Vec<Option<Piece>> = Vec::with_capacity(plan.len());
        for p in plan {
            mine.push(match p {
                Planned::ChunkedOut { pieces, .. } => pieces
                    .get(index)
                    .and_then(|m| m.lock().map_or_else(|e| e.into_inner().take(), |mut g| g.take())),
                _ => None,
            });
        }
        // Layout: whole arrays first (copied once per run and instance), then chunk arrays.
        let mut offsets = Vec::with_capacity(plan.len());
        let mut at = ALIGN; // keep address 0 unused
        for p in plan {
            if let Planned::All(d) = p {
                offsets.push(at);
                at = align(at + d.len() * d.elem().size() as usize);
            } else {
                offsets.push(0);
            }
        }
        for (i, p) in plan.iter().enumerate() {
            if let Some(elem) = p.chunk_elem() {
                offsets[i] = at;
                at = align(at + n * elem.size() as usize);
            }
        }
        if at > u32::MAX as usize {
            return Err(Diagnostic::error(codes::ARGS, "one chunk's data exceeds 4 GiB")
                .file(self.file())
                .fix("use a smaller chunk size"));
        }
        let have = slot.memory.data_size(&slot.store);
        if at > have {
            let pages = (at - have).div_ceil(65_536) as u64;
            slot.memory.grow(&mut slot.store, pages).map_err(|e| {
                Diagnostic::error(codes::ARGS, format!("cannot grow job memory: {e}")).file(self.file())
            })?;
        }
        let refresh_shared = slot.shared_run != run_id;
        {
            let mem = slot.memory.data_mut(&mut slot.store);
            for ((p, piece), &off) in plan.iter().zip(&mine).zip(&offsets) {
                match (p, piece) {
                    (Planned::All(d), _) if refresh_shared => {
                        let src = d.bytes();
                        mem[off..off + src.len()].copy_from_slice(src);
                    }
                    (Planned::ChunkedIn(d), _) => {
                        let src = d.slice(range.clone()).bytes();
                        mem[off..off + src.len()].copy_from_slice(src);
                    }
                    (Planned::ChunkedOut { .. }, Some(piece)) => {
                        let src = piece.data().bytes();
                        mem[off..off + src.len()].copy_from_slice(src);
                    }
                    _ => {}
                }
            }
        }
        slot.shared_run = run_id;
        let mut params = Vec::with_capacity(plan.len() * 2);
        for (p, &off) in plan.iter().zip(&offsets) {
            match p {
                Planned::ChunkedIn(_) | Planned::ChunkedOut { .. } => {
                    params.push(Val::I32(off as i32));
                    params.push(Val::I32(n as i32));
                }
                Planned::All(d) => {
                    params.push(Val::I32(off as i32));
                    params.push(Val::I32(d.len() as i32));
                }
                Planned::Scalar(v) => params.push(*v),
                Planned::ChunkStart => params.push(Val::I32(range.start as i32)),
            }
        }
        let mut results = match info.returns {
            ParamType::Void => vec![],
            ParamType::Number => vec![Val::F64(0)],
            _ => vec![Val::I32(0)],
        };
        let func = slot.funcs[&info.name];
        if self.compiled.safety.checked() {
            let ticks = self.time_limit_ms.load(Ordering::Relaxed).div_ceil(EPOCH_MS);
            slot.store.set_epoch_deadline(ticks);
        }
        func.call(&mut slot.store, &params, &mut results)
            .map_err(|e| self.trap_diagnostic(info, &range, e))?;
        // Copy writable chunk arrays back.
        let mem = slot.memory.data(&slot.store);
        for ((p, piece), &off) in plan.iter().zip(&mut mine).zip(&offsets) {
            if let (Planned::ChunkedOut { .. }, Some(piece)) = (p, piece) {
                let dst = piece.bytes_mut();
                let len = dst.len();
                dst.copy_from_slice(&mem[off..off + len]);
            }
        }
        Ok(match (info.returns, results.first()) {
            (ParamType::Number, Some(Val::F64(bits))) => Some(canonical(f64::from_bits(*bits))),
            (ParamType::I32, Some(Val::I32(v))) => Some(*v as f64),
            (ParamType::Boolean, Some(Val::I32(v))) => Some((*v != 0) as i32 as f64),
            _ => None,
        })
    }

    fn trap_diagnostic(
        &self,
        info: &FunctionInfo,
        range: &std::ops::Range<usize>,
        e: wasmtime::Error,
    ) -> Diagnostic {
        let chunk = format!("chunk {}..{}", range.start, range.end);
        if let Some(t) = e.downcast_ref::<JobTrap>() {
            let (msg, fix) = match t.kind {
                trap::INDEX => (
                    format!(
                        "index {} is outside the array (length {}) in `{}`, {chunk}",
                        t.a, t.b, info.name
                    ),
                    "chunked arrays are indexed from 0 to chunk length - 1; check the loop bound (use `a.length`)",
                ),
                trap::NO_RETURN => (
                    format!(
                        "`{}` reached its end without returning a value, {chunk}",
                        info.name
                    ),
                    "add a `return` on every path",
                ),
                _ => (
                    format!("integer remainder by zero in `{}`, {chunk}", info.name),
                    "check the divisor, or use number (float) operands, which give NaN like JavaScript",
                ),
            };
            let (file, line) = self.compiled.trap_place(t.line);
            return Diagnostic::error(codes::TRAP, msg)
                .file(file)
                .at(Some(line as usize), None)
                .fix(fix);
        }
        if let Some(Trap::Interrupt) = e.downcast_ref::<Trap>() {
            return Diagnostic::error(
                codes::TIMEOUT,
                format!(
                    "`{}` ran longer than {} ms on {chunk}",
                    info.name,
                    self.time_limit_ms.load(Ordering::Relaxed)
                ),
            )
            .file(self.file())
            .fix("look for a loop whose condition never becomes false");
        }
        Diagnostic::error(codes::TRAP, format!("`{}` stopped: {e}, {chunk}", info.name)).file(self.file())
    }
}

/// The one NaN results may contain (see `compile::FnCtx::canonical_nan`).
fn canonical(x: f64) -> f64 {
    if x.is_nan() { f64::NAN } else { x }
}

/// `name: type, ...` of a function, for messages.
pub fn signature(info: &FunctionInfo) -> String {
    info.params
        .iter()
        .map(|(n, p)| format!("{n}: {}", p.ts_name()))
        .collect::<Vec<_>>()
        .join(", ")
}
