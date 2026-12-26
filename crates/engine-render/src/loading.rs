//! Loading the next scene without freezing the window (AST-8, decision 0552).
//!
//! A window loop holds scene changes ([`Sim::hold_scene_changes`]). When a tick asks for one,
//! [`SceneLoading`] reads the scene file on the background threads of [`Jobs::later`], hands
//! the text to the simulation, then waits while the renderer streams the new scene's models
//! in under its per-frame upload budget. No tick runs meanwhile; every frame shows the
//! scene's [`LoadingCard`] over the picture. The change still happens after the tick that
//! asked, so the ticks are the same whether loading took one frame or a hundred.
//!
//! The loop owns one `SceneLoading` on its stack frame; it holds the card copied from the
//! world that asked and a [`Later`] for the file read, nothing the world sees.

use crate::extract::{UiDraw, UiLook};
use engine_core::Sim;
use engine_core::ready::LoadingCard;
use engine_core::spatial::{Color, Vec2};
use engine_core::ui::{Anchor, UiNode};
use engine_jobs::{Jobs, Later};

/// Above any game layer, below the development overlay.
const LAYER: i32 = i32::MAX - 32;
/// Not scene entities: card draws use ids no scene uses.
const ENTITY: u64 = u64::MAX - 128;
const BAR_W: f32 = 320.0;
const BAR_H: f32 = 6.0;
const TIP: f32 = 16.0;

/// Where a loading is.
enum Phase {
    Idle,
    /// The scene file is being read off the frame.
    Reading(Later<Result<String, String>>),
    /// The new world is in place; its models stream in. `prepared` says a frame of the new
    /// world was prepared, so every model it draws was asked for.
    Uploading {
        prepared: bool,
    },
}

/// What [`SceneLoading::update`] tells the loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadStep {
    /// Nothing loads: tick and draw as usual.
    Idle,
    /// A scene loads: run no tick this frame and draw the card over the picture.
    Busy,
    /// Loading ended this frame: drop cached assets the new scene does not draw
    /// ([`crate::renderer::Renderer::trim`]), restart the tick clock, then tick as usual.
    Done,
}

/// One loop's scene loading; see the module docs.
pub struct SceneLoading {
    phase: Phase,
    card: LoadingCard,
    tip: Option<String>,
    /// Most models seen loading at once in this loading, for the bar.
    most: usize,
    progress: f32,
    /// Frames this loading has taken so far.
    frames: u32,
}

impl Default for SceneLoading {
    fn default() -> Self {
        Self::new()
    }
}

impl SceneLoading {
    pub fn new() -> Self {
        Self {
            phase: Phase::Idle,
            card: LoadingCard::default(),
            tip: None,
            most: 0,
            progress: 0.0,
            frames: 0,
        }
    }

    /// Whether a scene is loading (no ticks may run).
    pub fn busy(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }

    /// Frames the current (or last) loading took.
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Call once per frame before ticking, with the renderer's
    /// [`models_loading`](crate::renderer::Renderer::models_loading) count.
    pub fn update(&mut self, sim: &mut Sim, models_loading: usize) -> LoadStep {
        if let Phase::Idle = self.phase {
            let Some(file) = sim.held_scene_change().map(std::path::Path::to_path_buf) else {
                return LoadStep::Idle;
            };
            self.card = sim
                .world
                .get_resource::<LoadingCard>()
                .cloned()
                .unwrap_or_default();
            let tips = &self.card.tips;
            self.tip = (!tips.is_empty()).then(|| tips[(sim.tick() % tips.len() as u64) as usize].clone());
            self.most = 0;
            self.progress = 0.0;
            self.frames = 0;
            // The same reading as the simulation's own, so a failed read records the same event.
            self.phase = Phase::Reading(Jobs::shared().later(move || engine_core::sim::read_scene(&file)));
        }
        self.frames += 1;
        if let Phase::Reading(later) = &mut self.phase {
            match later.take() {
                Some(text) => {
                    sim.finish_scene_change(Some(text));
                    self.phase = Phase::Uploading { prepared: false };
                    self.progress = 0.1;
                }
                None => return LoadStep::Busy,
            }
        }
        if let Phase::Uploading { prepared } = self.phase {
            self.most = self.most.max(models_loading);
            if prepared && models_loading == 0 {
                self.phase = Phase::Idle;
                self.progress = 1.0;
                return LoadStep::Done;
            }
            if self.most > 0 {
                let done = (self.most - models_loading) as f32 / self.most as f32;
                self.progress = 0.1 + 0.9 * done;
            }
        }
        LoadStep::Busy
    }

    /// For a loop that ticks without drawing (a hidden window, decision 0970): reads and
    /// installs a held scene change without waiting for its models, which nothing asks for
    /// until a frame is prepared; [`SceneLoading::update`] waits for them then. Returns true
    /// on the call that installed a scene, so the loop can restart its tick clock.
    pub fn update_unseen(&mut self, sim: &mut Sim) -> bool {
        if matches!(self.phase, Phase::Uploading { .. }) {
            if sim.held_scene_change().is_none() {
                return false;
            }
            // The scene that replaced the loading one asked for another change.
            self.phase = Phase::Idle;
        }
        let _ = self.update(sim, 0);
        matches!(self.phase, Phase::Uploading { .. })
    }

    /// Call after the renderer prepared a frame of the world: once the new world was
    /// prepared, every model it draws is loaded or asked for.
    pub fn prepared(&mut self) {
        if let Phase::Uploading { prepared } = &mut self.phase {
            *prepared = true;
        }
    }

    /// The card's screen draws for a `width` x `height` window: appended to the frame's UI
    /// while [`SceneLoading::busy`].
    pub fn draws(&self, width: f32, height: f32) -> Vec<UiDraw> {
        card_draws(&self.card, self.tip.as_deref(), self.progress, (width, height))
    }
}

fn rgba(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

fn draw(n: u64, anchor: Anchor, offset: (f32, f32), size: (f32, f32), layer: i32, look: UiLook) -> UiDraw {
    UiDraw {
        entity: ENTITY + n,
        node: UiNode {
            anchor,
            offset: Vec2 {
                x: offset.0,
                y: offset.1,
            },
            size: Vec2 { x: size.0, y: size.1 },
            layer,
        },
        look,
        clip: None,
        rotate: None,
        view: None,
        follow: None,
    }
}

/// The card: background over the whole screen (twice its size, so a UI scale cannot uncover
/// an edge), the picture, the bar's track and fill, and the tip.
pub fn card_draws(card: &LoadingCard, tip: Option<&str>, progress: f32, screen: (f32, f32)) -> Vec<UiDraw> {
    let (w, h) = (screen.0.max(1.0), screen.1.max(1.0));
    let bar = rgba(card.bar);
    let mut out = vec![draw(
        0,
        Anchor::Center,
        (0.0, 0.0),
        (w * 2.0, h * 2.0),
        LAYER,
        UiLook::Rect {
            color: rgba(card.background),
        },
    )];
    if !card.image.is_empty() {
        out.push(draw(
            1,
            Anchor::Center,
            (0.0, 0.0),
            (w, h),
            LAYER + 1,
            UiLook::Image {
                image: card.image.clone(),
                color: [1.0; 4],
            },
        ));
    }
    let bar_y = -h * 0.12;
    out.push(draw(
        2,
        Anchor::Bottom,
        (0.0, bar_y),
        (BAR_W, BAR_H),
        LAYER + 2,
        UiLook::Rect {
            color: [bar[0], bar[1], bar[2], bar[3] * 0.25],
        },
    ));
    let fill = BAR_W * progress.clamp(0.0, 1.0);
    out.push(draw(
        3,
        Anchor::Bottom,
        ((fill - BAR_W) * 0.5, bar_y),
        (fill.max(1.0), BAR_H),
        LAYER + 3,
        UiLook::Rect { color: bar },
    ));
    if let Some(tip) = tip {
        // The built-in font is 8 pixels per character at size 8.
        let width = tip.chars().count() as f32 * TIP;
        out.push(draw(
            4,
            Anchor::Bottom,
            (0.0, bar_y + BAR_H + TIP * 1.5),
            (width.min(w), TIP),
            LAYER + 2,
            UiLook::Text {
                text: tip.to_string(),
                size: TIP,
                color: bar,
            },
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_covers_the_screen_and_fills_its_bar() {
        let card = LoadingCard {
            image: "art/title.png".into(),
            tips: vec!["one".into()],
            ..LoadingCard::default()
        };
        let empty = card_draws(&card, Some("one"), 0.0, (800.0, 600.0));
        assert_eq!(empty.len(), 5);
        assert_eq!((empty[0].node.size.x, empty[0].node.size.y), (1600.0, 1200.0));
        assert!(matches!(&empty[1].look, UiLook::Image { image, .. } if image == "art/title.png"));
        let half = card_draws(&card, None, 0.5, (800.0, 600.0));
        assert_eq!(half.len(), 4, "no tip line");
        assert_eq!(half[3].node.size.x, BAR_W * 0.5);
        assert!(half.iter().all(|d| d.node.layer >= LAYER));
    }
}
