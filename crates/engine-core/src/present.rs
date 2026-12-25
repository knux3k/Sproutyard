//! Whether any entity has a component, read from archetypes only.
//!
//! Building a `QueryState` walks every archetype and allocates its access sets, which costs
//! more than an idle module's whole tick. A module whose component no entity has can check
//! [`any`] first and skip building the query. This allocates nothing.

use bevy_ecs::component::Component;
use bevy_ecs::world::World;

/// True when at least one entity has `C`. False when `C` was never added to this world.
pub fn any<C: Component>(world: &World) -> bool {
    world
        .components()
        .component_id::<C>()
        .is_some_and(|id| world.archetypes().iter().any(|a| !a.is_empty() && a.contains(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Component)]
    struct Mark;

    #[test]
    fn follows_the_entities_that_have_it() {
        let mut w = World::new();
        assert!(!any::<Mark>(&w));
        let e = w.spawn(Mark).id();
        assert!(any::<Mark>(&w));
        w.entity_mut(e).remove::<Mark>();
        assert!(!any::<Mark>(&w));
        w.spawn(Mark);
        w.clear_entities();
        assert!(!any::<Mark>(&w));
    }
}
