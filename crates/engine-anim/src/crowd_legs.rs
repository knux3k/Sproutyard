//! The leg lengths of crowd bodies (package ANI-16, decision 0838), which the stride of a copy
//! depends on: for every `CrowdDraw` with a `CrowdGait`, worked out from its bake's legs and the
//! body table, into [`CrowdGaits`]. Presentation: nothing here is saved or hashed.
//!
//! Ownership: [`Bakes`] owns the body section of each bake read (without its pose images) and a
//! copy of the bodies last measured, so a tick measures only bodies that changed; the lengths
//! go out behind an `Arc` in `CrowdGaits`.

use bevy_ecs::prelude::*;
use engine_assets::body::{BodyBake, BodyRecord};
use engine_assets::body_walk::{leg_measures, plan_of};
use engine_core::gait::{BodyLegs, CrowdGaits, CrowdLegs};
use engine_core::reload::AssetChanges;
use engine_core::scene::SceneId;
use engine_core::spatial::{Body, BodyTable, CrowdDraw, CrowdGait};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// Bodies measured a tick per crowd (about 2 microseconds each): a table filled at once is
/// measured over a few ticks, its copies striding as the bake's own body until then.
const PER_TICK: usize = 256;

/// What [`update`] keeps between ticks.
#[derive(Resource, Default)]
pub(crate) struct Bakes {
    /// By bake file: its body section, or `None` for a file without legs or that did not read
    /// (the renderer reports that one).
    files: BTreeMap<String, Option<Arc<BodyBake>>>,
    /// By draw entity.
    seen: BTreeMap<u64, Seen>,
}

/// The bodies one crowd's lengths were worked out from.
struct Seen {
    file: String,
    version: Option<u64>,
    bodies: Vec<Body>,
}

/// Reads the bakes crowds with legs name: new ones, and those among `changed`. Files are read
/// here only, never during a tick.
pub(crate) fn load(world: &mut World, dir: &Path, changed: Option<&AssetChanges>) {
    let names: Vec<String> = world
        .query_filtered::<&CrowdDraw, With<CrowdGait>>()
        .iter(world)
        .map(|d| d.bake.clone())
        .collect();
    let mut bakes = world.remove_resource::<Bakes>().unwrap_or_default();
    if let Some(changed) = changed {
        bakes.files.retain(|f, _| !changed.touches(f));
        let Bakes { files, seen } = &mut bakes;
        seen.retain(|_, s| files.contains_key(&s.file));
    }
    for file in names {
        bakes.files.entry(file).or_insert_with_key(|file| {
            let mut body = engine_assets::crowd::load_crowd_bake(file, dir).ok()?.body?;
            body.gait.as_ref()?;
            // Bone lengths are the same in every frame: the first is all the lengths need.
            body.local.truncate(body.nodes.len());
            body.local.shrink_to_fit();
            Some(Arc::new(body))
        });
    }
    world.insert_resource(bakes);
    update(world);
}

/// What the stride of the body `record` of `bake` depends on, at `stance`.
pub fn measure(bake: &BodyBake, record: &BodyRecord, stance: f32) -> BodyLegs {
    let Some(gait) = bake.gait.as_ref() else {
        return BodyLegs::default();
    };
    let plan = plan_of(gait, record, stance);
    let [back, front, far] = leg_measures(bake, gait, record, plan.as_ref());
    BodyLegs {
        back,
        front,
        far,
        stance,
        contact: plan.as_ref().map_or(1.0, |p| p.contact()),
        share: plan.as_ref().map_or(1.0, |p| p.stride()),
    }
}

/// Brings [`CrowdGaits`] up to the body table (a system of the animation module).
pub(crate) fn update(world: &mut World) {
    let draws: Vec<(u64, String, f32)> = world
        .query::<(&SceneId, &CrowdDraw, &CrowdGait)>()
        .iter(world)
        .map(|(id, d, g)| (id.0, d.bake.clone(), g.arms))
        .collect();
    let had = world
        .get_resource::<CrowdGaits>()
        .is_some_and(|g| !g.0.is_empty());
    if draws.is_empty() && !had {
        return;
    }
    let (Some(mut bakes), mut gaits) = (
        world.remove_resource::<Bakes>(),
        world.remove_resource::<CrowdGaits>().unwrap_or_default(),
    ) else {
        return;
    };
    gaits.0.retain(|id, _| draws.iter().any(|d| d.0 == *id));
    bakes.seen.retain(|id, _| draws.iter().any(|d| d.0 == *id));
    let table = world.get_resource::<BodyTable>();
    let version = table.map(BodyTable::version);
    for (id, file, arms) in draws {
        let Some(Some(bake)) = bakes.files.get(&file) else {
            gaits.0.remove(&id);
            continue;
        };
        let Some(gait) = bake.gait.as_ref() else {
            continue;
        };
        if bakes.seen.get(&id).is_none_or(|s| s.file != file) {
            bakes.seen.insert(
                id,
                Seen {
                    file,
                    version: None,
                    bodies: Vec::new(),
                },
            );
            gaits.0.insert(
                id,
                Arc::new(CrowdLegs {
                    weight: gait.weight,
                    arms,
                    plain: measure(bake, &BodyRecord::default(), gait.stance),
                    bodies: Vec::new(),
                }),
            );
        }
        if let Some(legs) = gaits.0.get_mut(&id).filter(|l| l.arms != arms) {
            Arc::make_mut(legs).arms = arms;
        }
        let (Some(seen), Some(legs), Some(table)) = (bakes.seen.get_mut(&id), gaits.0.get_mut(&id), table)
        else {
            continue;
        };
        if seen.version == version {
            continue;
        }
        let bodies = table.shared();
        let legs = Arc::make_mut(legs);
        // Until it is measured a body strides as the bake's own; `set` bits no body has mark it.
        const UNSEEN: Body = Body {
            set: u32::MAX,
            channels: [0; 32],
            stance: 1,
            legs: [0; 8],
        };
        seen.bodies.resize(bodies.len(), UNSEEN);
        legs.bodies.resize(bodies.len(), legs.plain);
        let mut left = PER_TICK;
        let changed = bodies.iter().zip(&mut seen.bodies).zip(&mut legs.bodies).skip(1);
        for ((b, was), out) in changed {
            if b == was {
                continue;
            }
            if left == 0 {
                break;
            }
            left -= 1;
            let record = BodyRecord {
                set: b.set,
                channels: b.channels,
                stance: b.stance,
                legs: b.legs,
            };
            *out = measure(bake, &record, f32::from(b.stance) / 65535.0);
            *was = *b;
        }
        if left > 0 {
            seen.version = version;
        }
    }
    world.insert_resource(bakes);
    world.insert_resource(gaits);
}
