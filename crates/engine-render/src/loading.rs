//! Loading the next scene without freezing the window or the headset (AST-8, decisions 0552,
//! 0909, 0918 and 0919).
//!
//! A loop holds scene changes ([`Sim::hold_scene_changes`]). When a tick asks for one,
//! [`SceneLoading`] has the simulation build the new world on its build thread
//! ([`Sim::begin_scene_change`]: the file is read and every module's init runs there), puts
//! it in place on the loop's thread once it is built ([`Sim::poll_build`]), then waits while
//! the renderer brings the new world's meshes, textures and pipelines in a few milliseconds a
//! frame ([`crate::renderer::Renderer::prepare_step`], pipelines on a worker thread) and
//! streams its models in under the per-frame upload budget. One frame then draws the world
//! under the card, so its first picture is complete when the card goes. A save load built the
//! same way ([`Sim::begin_restore`], [`Sim::begin_restore_read`]) shows the same card. No tick runs
//! meanwhile; every frame shows the scene's [`LoadingCard`] (over the picture in a window, as
//! a card placed in the world in a headset). The change still happens after the tick that
//! asked, so the ticks are the same whether loading took one frame or a hundred.
//!
//! The loop owns one `SceneLoading` on its stack frame; it holds the card copied from the
//! world that asked, nothing the world sees. The build itself belongs to the `Sim`.

use crate::extract::{UiDraw, UiLook};
use engine_core::Sim;
use engine_core::ready::LoadingCard;
use engine_core::spatial::{Color, Vec2};
use engine_core::ui::{Anchor, UiNode};

/// Above any game layer, below the development overlay.
const LAYER: i32 = i32::MAX - 32;
/// Not scene entities: card draws use ids no scene uses.
const ENTITY: u64 = u64::MAX - 128;
const BAR_W: f32 = 320.0;
const BAR_H: f32 = 6.0;
const TIP: f32 = 16.0;
/// The bar while the world is built: a small share, so the upload's share shows movement.
const BUILDING: f32 = 0.1;

/// Where a loading is.
enum Phase {
    Idle,
    /// The new world is being built on the simulation's build thread; it is committed here
    /// (a save host that began a restore takes its result from the `Sim`).
    Building,
    /// The new world is in place; its meshes, textures and pipelines come in a step at a time
    /// ([`crate::renderer::Renderer::prepare_step`], decision 0919) and its models stream in.
    /// `complete` says the last prepared frame left nothing for later.
    Uploading {
        complete: bool,
    },
    /// Everything the new world draws is on the GPU: one frame draws it under the card, so
    /// what a first drawing makes is made before a player sees it. Then loading ends.
    Ready,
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
    /// Loadings started so far, so a headset knows when to paint and place a new card.
    count: u32,
    /// Units the last prepared frame left for later (decision 0919), for the bar.
    left: u32,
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
            count: 0,
            left: 0,
        }
    }

    /// Whether a scene is loading (no ticks may run).
    pub fn busy(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }

    /// Whether the new world is in place and its parts come in: prepare its frames, with
    /// [`crate::renderer::Renderer::prepare_step`] while [`SceneLoading::busy`].
    pub fn uploading(&self) -> bool {
        matches!(self.phase, Phase::Uploading { .. } | Phase::Ready)
    }

    /// Whether this frame may draw the world (decision 0919): when nothing loads, and on the
    /// loading's last frame, under the card, once everything the new world draws is on the
    /// GPU. Other loading frames show only the card.
    pub fn draw_world(&self) -> bool {
        matches!(self.phase, Phase::Idle | Phase::Ready)
    }

    /// Frames the current (or last) loading took.
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Loadings started so far.
    pub fn count(&self) -> u32 {
        self.count
    }

    /// The card of the current (or last) loading, its tip and the bar's progress (0 to 1).
    pub fn card(&self) -> (&LoadingCard, Option<&str>, f32) {
        (&self.card, self.tip.as_deref(), self.progress)
    }

    /// Call once per frame before ticking, with the renderer's
    /// [`models_loading`](crate::renderer::Renderer::models_loading) count. A panic in a
    /// module's init panics again here.
    pub fn update(&mut self, sim: &mut Sim, models_loading: usize) -> LoadStep {
        if let Phase::Idle = self.phase {
            let asked = sim.held_scene_change().is_some();
            if !asked && !sim.building() {
                return LoadStep::Idle;
            }
            self.card = sim
                .world
                .get_resource::<LoadingCard>()
                .cloned()
                .unwrap_or_default();
            let tips = &self.card.tips;
            self.tip = (!tips.is_empty()).then(|| tips[(sim.tick() % tips.len() as u64) as usize].clone());
            self.most = 0;
            self.left = 0;
            self.progress = 0.0;
            self.frames = 0;
            self.count += 1;
            // The file is read and the world built on the build thread (decision 0909); a
            // failed read records the same event as a read on this thread.
            if asked {
                sim.begin_scene_change(None);
            }
            self.phase = Phase::Building;
        }
        self.frames += 1;
        if let Phase::Building = self.phase {
            if sim.building() && sim.poll_build().is_none() {
                self.progress = BUILDING * (1.0 - 1.0 / (1.0 + self.frames as f32 / 30.0));
                return LoadStep::Busy;
            }
            self.phase = Phase::Uploading { complete: false };
            self.progress = BUILDING;
        }
        if let Phase::Ready = self.phase {
            self.phase = Phase::Idle;
            self.progress = 1.0;
            return LoadStep::Done;
        }
        if let Phase::Uploading { complete } = self.phase {
            let waiting = models_loading + self.left as usize;
            self.most = self.most.max(waiting);
            if complete && models_loading == 0 {
                self.phase = Phase::Ready;
                self.progress = 1.0;
                return LoadStep::Busy;
            }
            if self.most > 0 {
                let done = (self.most - waiting.min(self.most)) as f32 / self.most as f32;
                self.progress = BUILDING + (1.0 - BUILDING) * done;
            }
        }
        LoadStep::Busy
    }

    /// For a loop that ticks without drawing (a hidden window, decision 0970): builds and
    /// installs a held scene change or save load without waiting for its models and pipelines,
    /// which nothing asks for until a frame is prepared; [`SceneLoading::update`] brings them
    /// in then. Returns true on the call that installed a world, so the loop can restart its
    /// tick clock.
    pub fn update_unseen(&mut self, sim: &mut Sim) -> bool {
        if self.uploading() {
            if sim.held_scene_change().is_none() && !sim.building() {
                return false;
            }
            // The world that replaced the loading one asked for another.
            self.phase = Phase::Idle;
        }
        let _ = self.update(sim, 0);
        self.uploading()
    }

    /// Call after the renderer prepared a frame of the world, with the units its
    /// [`prepare_step`](crate::renderer::Renderer::prepare_step) left (0 for a whole
    /// [`prepare`](crate::renderer::Renderer::prepare)). Once a frame of the new world left
    /// none, every model it draws is loaded or asked for, and every mesh, texture and
    /// pipeline it draws with is on the GPU.
    pub fn prepared(&mut self, left: u32) {
        if let Phase::Uploading { complete } = &mut self.phase {
            *complete = left == 0;
            self.left = left;
        }
    }

    /// The loop is ending (a closed window, an ended session; decision 0918): a world being
    /// built is waited for and put in place, and a change not yet begun is made, as a headless
    /// run would. When this returns no build thread is left. A close the game hears (a
    /// recorded action queued meanwhile) reaches the new world, which the input carries into.
    pub fn finish(&mut self, sim: &mut Sim) {
        sim.finish_build();
        sim.finish_scene_change(None);
        self.phase = Phase::Idle;
    }

    /// The card's screen draws for a `width` x `height` window: appended to the frame's UI
    /// while [`SceneLoading::busy`].
    pub fn draws(&self, width: f32, height: f32) -> Vec<UiDraw> {
        card_draws(&self.card, self.tip.as_deref(), self.progress, (width, height))
    }
}

/// A scene's loading card as one picture, for a headset's card layer (decision 0918): the
/// window's parts (ground, picture, tip, bar) painted on the CPU at the layer's size, then
/// drawn like the start card ([`crate::title_card::CardPicture`]). Only the bar's rows are
/// uploaded again as it fills.
///
/// Ownership: the loop owns one per loading on its stack frame, with the CPU copy of the
/// pixels (a few megabytes), and drops both when the loading ends.
pub struct LoadingPicture {
    picture: crate::title_card::CardPicture,
    img: engine_assets::Image,
    background: [u8; 3],
    bar: [u8; 3],
    /// The bar as last painted, in steps of the bar's width.
    painted: Option<u32>,
}

/// The sRGB bytes of a linear colour.
fn srgb3(c: Color) -> [u8; 3] {
    use engine_assets::card_image::srgb_byte;
    [srgb_byte(c.r), srgb_byte(c.g), srgb_byte(c.b)]
}

impl LoadingPicture {
    /// Paints `card` with `tip` for a `size` target of `format`; the picture is read from
    /// `base_dir` as a window's renderer reads it (left out when it cannot be read).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        card: (&LoadingCard, Option<&str>),
        base_dir: &std::path::Path,
    ) -> Result<Self, String> {
        let (card, tip) = card;
        let image = (!card.image.is_empty())
            .then(|| engine_assets::load_image(&card.image, base_dir).ok())
            .flatten();
        let (background, bar) = (srgb3(card.background), srgb3(card.bar));
        let look = engine_assets::card_image::LoadingLook {
            background,
            bar,
            image: image.as_ref(),
            tip,
        };
        let img = engine_assets::card_image::paint_loading(size.0, size.1, &look)?;
        let picture = crate::title_card::CardPicture::from_image(device, queue, format, &img, background);
        Ok(Self {
            picture,
            img,
            background,
            bar,
            painted: None,
        })
    }

    /// The target size the picture was painted for.
    pub fn size(&self) -> (u32, u32) {
        self.picture.size()
    }

    /// Records the card with its bar at `progress` over `view` (cleared to black first).
    pub fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        progress: f32,
    ) {
        let (x0, _, x1, _) = engine_assets::card_image::loading_bar_rect(self.img.width, self.img.height);
        let step = ((x1 - x0) as f32 * progress.clamp(0.0, 1.0)).round() as u32;
        if self.painted != Some(step) {
            let look = engine_assets::card_image::LoadingLook {
                background: self.background,
                bar: self.bar,
                image: None,
                tip: None,
            };
            let (first, rows) = engine_assets::card_image::paint_loading_bar(&mut self.img, progress, &look);
            self.picture.write_rows(queue, &self.img, first, rows);
            self.painted = Some(step);
        }
        let look = crate::title_card::CardLook {
            content: 1.0,
            cover: 1.0,
        };
        self.picture.draw(queue, encoder, view, look, true);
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
