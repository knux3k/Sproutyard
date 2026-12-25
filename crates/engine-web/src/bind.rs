//! The functions a page calls (wasm-bindgen exports). Errors come back as JavaScript
//! exceptions carrying the engine's message.

use std::path::Path;

use wasm_bindgen::prelude::*;

/// Runs when the module loads: a panic's message goes to the browser console (a page would
/// otherwise see only "unreachable").
#[wasm_bindgen(start)]
pub fn started() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&JsValue::from_str(&format!("sproutyard panicked: {info}")));
    }));
}

/// Mounts the game's pack (the bytes of `game.pack`, fetched by the page).
#[wasm_bindgen]
pub fn mount_pack(bytes: Vec<u8>) -> Result<(), JsError> {
    crate::mount(bytes).map_err(|e| JsError::new(&e))
}

/// Runs a scenario file of the mounted game; returns `{state_hash, tick, entities}` as JSON.
#[wasm_bindgen]
pub fn run_test(test: &str) -> Result<String, JsError> {
    crate::run_test(Path::new(crate::GAME_ROOT), test)
        .map(|o| o.to_json())
        .map_err(|e| JsError::new(&e))
}

/// Runs a scene of the mounted game for `ticks` ticks with `seed`, no input; with `saves`,
/// saving into a new folder in memory (not the page's).
#[wasm_bindgen]
pub fn run_scene(scene: &str, ticks: u64, seed: u64, saves: bool) -> Result<String, JsError> {
    let s = crate::Scenario {
        scene: scene.to_string(),
        input: None,
        ticks,
        seed,
        saves,
    };
    crate::run(Path::new(crate::GAME_ROOT), &s)
        .map(|o| o.to_json())
        .map_err(|e| JsError::new(&e))
}

/// Puts back a file of the page's save folder as the browser's storage kept it (decision
/// 0755). Call before `Game.start`, once per stored file.
#[wasm_bindgen]
pub fn saves_restore(name: &str, bytes: Vec<u8>) {
    crate::play::page_saves().restore(name, bytes);
}

/// Names in the page's save folder written, renamed or removed since the last call. For each,
/// store `saves_get(name)`, or delete the name when that is `undefined`, all in one storage
/// transaction, so a save and its backup and parts land together.
#[wasm_bindgen]
pub fn saves_changed() -> Vec<String> {
    crate::play::page_saves().take_changed()
}

/// Names from `saves_changed` that the storage transaction did not keep (it failed or was
/// aborted): the next `saves_changed` lists them again.
#[wasm_bindgen]
pub fn saves_not_stored(names: Vec<String>) {
    crate::play::page_saves().not_stored(names);
}

/// The bytes of a file in the page's save folder, or `undefined` when there is none.
#[wasm_bindgen]
pub fn saves_get(name: &str) -> Option<Vec<u8>> {
    crate::play::page_saves().get(name)
}

/// Every file name in the page's save folder.
#[wasm_bindgen]
pub fn saves_names() -> Vec<String> {
    crate::play::page_saves().names()
}

/// A game playing on a canvas (stage two). The page calls `frame(performance.now())` from
/// `requestAnimationFrame` and `device("key:KeyW", 1)` from its key and mouse listeners.
#[wasm_bindgen]
pub struct Game(crate::play::Player);

#[wasm_bindgen]
impl Game {
    /// Loads `scene` from the mounted pack and opens WebGPU on `canvas`.
    pub async fn start(
        canvas: web_sys::HtmlCanvasElement,
        scene: String,
        seed: u64,
    ) -> Result<Game, JsError> {
        crate::play::Player::start(canvas, &scene, seed)
            .await
            .map(Game)
            .map_err(|e| JsError::new(&e))
    }

    /// Starts sound; call from a click or key handler (browsers refuse audio before one).
    pub fn enable_sound(&mut self) -> Result<(), JsError> {
        self.0.enable_sound().map_err(|e| JsError::new(&e))
    }

    /// A key or button changed: `input` is `key:<KeyboardEvent.code>` or `mouse:Left`.
    pub fn device(&mut self, input: &str, value: f32) -> Result<(), JsError> {
        self.0.device(input, value).map_err(|e| JsError::new(&e))
    }

    /// The cursor moved to canvas pixel (`x`, `y`) (device pixels), or left (`inside` false).
    pub fn pointer(&mut self, x: f32, y: f32, inside: bool) -> Result<(), JsError> {
        self.0.pointer(x, y, inside).map_err(|e| JsError::new(&e))
    }

    /// The left button went down or up at the cursor: screen panels and `UiButton` clicks.
    pub fn left(&mut self, down: bool) -> Result<(), JsError> {
        self.0.left(down).map_err(|e| JsError::new(&e))
    }

    /// A finger on the canvas: `phase` 0 down, 1 move, 2 up, 3 cancel; device pixels.
    pub fn touch(&mut self, id: u32, phase: u8, x: f32, y: f32) -> Result<(), JsError> {
        self.0
            .touch(u64::from(id), phase, x, y)
            .map_err(|e| JsError::new(&e))
    }

    /// The page is visible again: the time it was hidden is not caught up.
    pub fn resume(&mut self) {
        self.0.resume();
    }

    /// One animation frame at the page's clock `now_ms`; returns the ticks that ran.
    pub fn frame(&mut self, now_ms: f64) -> Result<u32, JsError> {
        self.0.frame(now_ms).map_err(|e| JsError::new(&e))
    }

    /// Exactly `ticks` ticks, then one drawn frame (tests).
    pub fn step(&mut self, ticks: u64) -> Result<(), JsError> {
        self.0.step(ticks).map_err(|e| JsError::new(&e))
    }

    /// Exactly `ticks` ticks, then a `width` by `height` RGBA picture drawn offscreen (tests).
    pub async fn capture(&mut self, ticks: u64, width: u32, height: u32) -> Result<Vec<u8>, JsError> {
        self.0
            .capture(ticks, width, height)
            .await
            .map_err(|e| JsError::new(&e))
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.0.resize(width, height);
    }

    /// Records the inputs from now on (off until then), for `recording`.
    pub fn record(&mut self) {
        self.0.record();
    }

    /// The input recording since `record`, as `*.inputs.json` text.
    pub fn recording(&self) -> String {
        self.0.recording()
    }

    /// The save slots as a menu shows them: JSON `{"slots": [{slot, label, tick, ...}]}`.
    pub fn slots(&self) -> String {
        self.0.slots()
    }

    /// Sounds started since sound was enabled.
    pub fn sounds_started(&self) -> u64 {
        self.0.sounds_started()
    }

    pub fn state_hash(&mut self) -> String {
        self.0.state_hash()
    }

    pub fn tick(&self) -> u64 {
        self.0.tick()
    }

    /// Frames drawn so far (a frame the canvas could not take is not counted).
    pub fn frames(&self) -> u64 {
        self.0.frames()
    }
}
