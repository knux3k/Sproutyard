//! The schema registry: every component and resource type the engine knows, by name.
//!
//! Types are described by `bevy_reflect`. The same reflection data drives three things,
//! so they cannot drift apart: JSON Schema output (`schema.rs`), scene reading, and
//! scene writing.

use crate::error::{Diagnostic, codes};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::resource::Resource;
use bevy_ecs::world::World;
use bevy_reflect::serde::{TypedReflectDeserializer, TypedReflectSerializer};
use bevy_reflect::{
    FromReflect, GetTypeRegistration, PartialReflect, Reflect, TypeInfo, TypePath, TypeRegistry, Typed,
};
use serde::de::DeserializeSeed;
use serde_json::Value;
use std::any::TypeId;
use std::collections::BTreeMap;

/// Whether a registered type lives on entities or once per world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Attached to entities.
    Component,
    /// One value per world.
    Resource,
}

/// Copies a registered value out of a world (`entity` is `None` for resources).
type CopyFn = fn(&World, Option<Entity>) -> Option<Box<dyn Reflect>>;

/// A type's own value rule (decision 0344): puts a value in its canonical form (for example
/// sorts a list) or says why it is refused. Run on every value read from JSON.
pub type CheckFn = fn(&mut dyn Reflect) -> Result<(), String>;

/// Type-erased operations for one registered type.
pub struct TypeEntry {
    /// Name used in scene files and the schema (the short type name, e.g. `Position`).
    pub name: &'static str,
    /// Component or resource.
    pub kind: Kind,
    /// The Rust type's id.
    pub type_id: TypeId,
    /// The full Rust path of the type.
    pub type_path: &'static str,
    /// Reflection data: field names, types and doc comments.
    pub info: &'static TypeInfo,
    /// Builds the concrete value from (possibly dynamic) reflected data.
    from_reflect: fn(&dyn PartialReflect) -> Option<Box<dyn Reflect>>,
    /// Inserts a concrete value (as returned by `from_reflect`). `entity` is `None` for resources.
    insert: InsertFn,
    /// Reads the value. `entity` is `None` for resources.
    get: for<'w> fn(&'w World, Option<Entity>) -> Option<&'w dyn Reflect>,
    /// Copies the value with the type's own `Clone` (fast; used to save off the tick).
    copy: CopyFn,
    /// Copies a value already out of a world (from [`Self::copy`]), with the same `Clone`.
    dup: fn(&dyn Reflect) -> Option<Box<dyn Reflect>>,
    /// Takes the value out; true when there was one. `entity` is `None` for resources.
    remove: RemoveFn,
    /// Makes the type known to a world before any value exists (components only), so
    /// queries that mention it optionally work on every world.
    init: fn(&mut World),
    /// The type's own value rule, if it has one (see [`Registry::set_check`]).
    check: Option<CheckFn>,
    /// Gets the value for writing (components only).
    get_mut: Option<crate::tween::GetMutFn>,
}

impl TypeEntry {
    /// Builds this type from a reflected value of the same shape, if it matches.
    pub fn from_reflect(&self, value: &dyn PartialReflect) -> Option<Box<dyn Reflect>> {
        (self.from_reflect)(value)
    }
    /// Inserts `value` (from [`Self::from_reflect`] of this entry). Fails when `entity` is
    /// missing for a component, no longer exists, or the value is another type's.
    pub fn insert(
        &self,
        world: &mut World,
        entity: Option<Entity>,
        value: Box<dyn Reflect>,
    ) -> Result<(), String> {
        (self.insert)(world, entity, value)
    }
    /// Reads the value off `entity` (a component) or the world (a resource, `entity` is `None`).
    pub fn get<'w>(&self, world: &'w World, entity: Option<Entity>) -> Option<&'w dyn Reflect> {
        (self.get)(world, entity)
    }

    /// An owned copy of the value (the type's `Clone`). `entity` is `None` for resources.
    pub fn copy(&self, world: &World, entity: Option<Entity>) -> Option<Box<dyn Reflect>> {
        (self.copy)(world, entity)
    }

    /// A second copy of `value` (one from [`Self::copy`] of this entry), with the type's own
    /// `Clone`. `None` when `value` is another type's.
    pub fn dup(&self, value: &dyn Reflect) -> Option<Box<dyn Reflect>> {
        (self.dup)(value)
    }

    /// Takes the value out of `world` (a live edit, decision 0350). True when there was one.
    /// `entity` is `None` for resources.
    pub fn remove(&self, world: &mut World, entity: Option<Entity>) -> bool {
        (self.remove)(world, entity)
    }

    /// Applies the type's own value rule to `value` (from [`Self::from_reflect`]): makes it
    /// canonical or says why it is refused. Types without a rule accept every value.
    pub fn check(&self, value: &mut dyn Reflect) -> Result<(), String> {
        self.check.map_or(Ok(()), |f| f(value))
    }
}

/// Every component and resource type a scene may name, by short type name. A [`Module`](crate::Module)
/// adds its own in `register`; the engine's types come from [`crate::default_registry`].
#[derive(Default)]
pub struct Registry {
    types: TypeRegistry,
    entries: BTreeMap<&'static str, TypeEntry>,
    /// Registration mistakes (a short name used twice), reported when a simulation is built
    /// from this registry (see [`Self::problems`]).
    problems: Vec<Diagnostic>,
    /// Migration steps a game module added for its own renamed types (decision 0696).
    migrations: Vec<crate::migrate::Step>,
    /// Save part functions of the modules that split their state (decision 0623).
    parts: Vec<crate::parts::PartFns>,
    /// Components the game declares as data (decision 0365); empty for most scenes.
    game: crate::game_data::GameTypes,
}

fn boxed_from_reflect<T: FromReflect>(v: &dyn PartialReflect) -> Option<Box<dyn Reflect>> {
    T::from_reflect(v).map(|t| Box::new(t) as Box<dyn Reflect>)
}

/// A second copy of a value of this entry's type, with the type's own `Clone` (decision
/// 0567: a rollback restores the same checkpoint more than once).
fn boxed_dup<T: Reflect + Clone>(v: &dyn Reflect) -> Option<Box<dyn Reflect>> {
    v.downcast_ref::<T>()
        .map(|t| Box::new(t.clone()) as Box<dyn Reflect>)
}

/// Takes a value out; `entity` is `None` for resources.
type RemoveFn = fn(&mut World, Option<Entity>) -> bool;

/// Inserts a concrete value; `entity` is `None` for resources.
type InsertFn = fn(&mut World, Option<Entity>, Box<dyn Reflect>) -> Result<(), String>;

fn downcast<T: Reflect + TypePath>(value: Box<dyn Reflect>) -> Result<T, String> {
    value
        .into_any()
        .downcast::<T>()
        .map(|b| *b)
        .map_err(|_| format!("a value of another type was given for `{}`", T::short_type_path()))
}

impl Registry {
    /// An empty registry (no built-ins). See [`crate::default_registry`].
    pub fn new() -> Self {
        Self {
            types: TypeRegistry::new(),
            entries: BTreeMap::new(),
            problems: Vec::new(),
            migrations: Vec::new(),
            parts: Vec::new(),
            game: crate::game_data::GameTypes::default(),
        }
    }

    /// The components a game declares as data (decision 0365), checked by scene validation
    /// beside the registered types.
    pub fn game(&self) -> &crate::game_data::GameTypes {
        &self.game
    }

    /// Sets the game's declared components (read with
    /// [`crate::game_data::GameTypes::for_dir`], which refuses names that are registered).
    pub fn set_game(&mut self, game: crate::game_data::GameTypes) {
        self.game = game;
    }

    /// Adds a migration step for a type this module renamed (decision 0696): loaders read
    /// the old name as the new one with a warning, and `project_upgrade` rewrites it.
    pub fn add_migration(&mut self, step: crate::migrate::Step) {
        self.migrations.push(step);
    }

    /// Adds a module's save part functions (decision 0623). A name already present is
    /// ignored, so a module registered twice splits once; a name that is not 1 to 32 of
    /// `a-z 0-9 _ -` is a registration problem.
    pub fn add_parts(&mut self, fns: crate::parts::PartFns) {
        self.insert_parts(self.parts.len(), fns);
    }

    /// [`Self::add_parts`], but `split` runs before that of every module added so far, the
    /// built-in ones among them (decision 1003): for a game that takes data out of a built-in
    /// component before the module that owns it does.
    pub fn add_parts_first(&mut self, fns: crate::parts::PartFns) {
        self.insert_parts(0, fns);
    }

    fn insert_parts(&mut self, at: usize, fns: crate::parts::PartFns) {
        if !crate::parts::valid_name(fns.name, 32) {
            self.problems.push(Diagnostic::error(
                codes::REGISTRY_BAD_NAME,
                format!(
                    "save part name `{}` is not 1 to 32 of a-z, 0-9, `_`, `-`",
                    fns.name
                ),
            ));
            return;
        }
        if self.parts.iter().all(|p| p.name != fns.name) {
            self.parts.insert(at, fns);
        }
    }

    /// Save part functions, in the order their `split` runs.
    pub fn parts(&self) -> &[crate::parts::PartFns] {
        &self.parts
    }

    /// The engine's migration steps, then the ones modules added, in table order.
    pub fn migrations(&self) -> Vec<crate::migrate::Step> {
        crate::migrate::ENGINE
            .iter()
            .chain(&self.migrations)
            .copied()
            .collect()
    }

    /// Makes component type `T` usable in scene files, operations and scripts. Derive
    /// `Component` and `Reflect`; its doc comments become the schema descriptions.
    pub fn register_component<T>(&mut self)
    where
        T: Component<Mutability = bevy_ecs::component::Mutable>
            + Reflect
            + FromReflect
            + Typed
            + TypePath
            + GetTypeRegistration
            + Clone,
    {
        self.add::<T>(
            Kind::Component,
            |world| {
                world.register_component::<T>();
            },
            |world, entity, value| {
                let entity = entity.ok_or("a component needs an entity")?;
                let value = downcast::<T>(value)?;
                let mut e = world.get_entity_mut(entity).map_err(|e| e.to_string())?;
                e.insert(value);
                Ok(())
            },
            |world, entity| {
                let entity = entity?;
                world.get::<T>(entity).map(|c| c as &dyn Reflect)
            },
            |world, entity| {
                let entity = entity?;
                world
                    .get::<T>(entity)
                    .map(|c| Box::new(c.clone()) as Box<dyn Reflect>)
            },
            |world, entity| {
                entity
                    .and_then(|e| world.get_entity_mut(e).ok())
                    .and_then(|mut e| e.take::<T>())
                    .is_some()
            },
        );
        // Only the type that was registered under the name (a duplicate is refused above).
        if let Some(entry) = self.entries.get_mut(T::short_type_path())
            && entry.type_id == TypeId::of::<T>()
        {
            entry.get_mut = Some(|world, entity| {
                world
                    .get_mut::<T>(entity)
                    .map(|c| c.into_inner() as &mut dyn Reflect)
            });
        }
    }

    /// Makes resource type `T` usable in scene files, like [`Registry::register_component`].
    pub fn register_resource<T>(&mut self)
    where
        T: Resource + Reflect + FromReflect + Typed + TypePath + GetTypeRegistration + Clone,
    {
        self.add::<T>(
            Kind::Resource,
            |_| {},
            |world, _, value| {
                world.insert_resource(downcast::<T>(value)?);
                Ok(())
            },
            |world, _| world.get_resource::<T>().map(|r| r as &dyn Reflect),
            |world, _| {
                world
                    .get_resource::<T>()
                    .map(|r| Box::new(r.clone()) as Box<dyn Reflect>)
            },
            |world, _| world.remove_resource::<T>().is_some(),
        );
    }

    fn add<T>(
        &mut self,
        kind: Kind,
        init: fn(&mut World),
        insert: InsertFn,
        get: for<'w> fn(&'w World, Option<Entity>) -> Option<&'w dyn Reflect>,
        copy: CopyFn,
        remove: RemoveFn,
    ) where
        T: Reflect + FromReflect + Typed + TypePath + GetTypeRegistration + Clone,
    {
        let name = T::short_type_path();
        if let Some(existing) = self.entries.get(name) {
            // The same type from two modules (the hands module and the headset module both
            // register `Grabbable` and `Held`, decision 0517): one entry, no problem.
            if existing.type_id == TypeId::of::<T>() {
                return;
            }
            // A programmer mistake at startup: the first registration stays, and building a
            // simulation from this registry fails with this diagnostic.
            self.problems.push(
                Diagnostic::error(
                    codes::REGISTRY_DUPLICATE,
                    format!(
                        "type name `{name}` is registered twice ({} and {})",
                        existing.type_path,
                        T::type_path()
                    ),
                )
                .fix("rename one of the types; scene files refer to types by short name"),
            );
            return;
        }
        self.types.register::<T>();
        self.entries.insert(
            name,
            TypeEntry {
                name,
                kind,
                type_id: TypeId::of::<T>(),
                type_path: T::type_path(),
                info: T::type_info(),
                from_reflect: boxed_from_reflect::<T>,
                insert,
                get,
                copy,
                dup: boxed_dup::<T>,
                remove,
                init,
                check: None,
                get_mut: None,
            },
        );
    }

    /// Registers every component type with `world` (no values are created), so systems
    /// and renderers can build queries over optional components that no entity has yet.
    pub fn init_world(&self, world: &mut World) {
        for e in self.entries.values() {
            (e.init)(world);
        }
        // The table `Tweens` writes through (decision 0352); not a registered type.
        world.insert_resource(crate::tween::ComponentAccess(
            self.entries
                .values()
                .filter_map(|e| e.get_mut.map(|f| (e.name, f)))
                .collect(),
        ));
        // The table text tokens and `UiBind` read through (decision 0528); not a registered type.
        world.insert_resource(crate::fields::ComponentRead(
            self.entries
                .values()
                .filter(|e| e.kind == Kind::Component)
                .map(|e| (e.name, e.get))
                .collect(),
        ));
        // Where each looked-up `<entity>` part was found (decision 0886); a cache only.
        world.insert_resource(crate::fields::FoundEntities::default());
    }

    /// Looks a type up by scene name.
    pub fn get(&self, name: &str) -> Option<&TypeEntry> {
        self.entries.get(name)
    }

    /// All entries, sorted by name.
    pub fn entries(&self) -> impl Iterator<Item = &TypeEntry> {
        self.entries.values()
    }

    /// Every registered type of `kind`, in name order.
    pub fn of_kind(&self, kind: Kind) -> impl Iterator<Item = &TypeEntry> {
        self.entries.values().filter(move |e| e.kind == kind)
    }

    /// The underlying `bevy_reflect` registry (includes field types).
    pub fn type_registry(&self) -> &TypeRegistry {
        &self.types
    }

    /// Registration mistakes found so far (empty when every type registered cleanly).
    pub fn problems(&self) -> &[Diagnostic] {
        &self.problems
    }

    /// Serializes a reflected value of a registered type to JSON.
    ///
    /// The value is written with `serde_json` (which prints `f32` in shortest round-trip
    /// form) and read back as a [`Value`], so `0.1_f32` is stored as `0.1`, not
    /// `0.10000000149011612`.
    pub fn to_json(&self, value: &dyn PartialReflect) -> Value {
        let ser = TypedReflectSerializer::new(value, &self.types);
        // Every registered type serializes (registration reflects all of its fields). If one
        // ever did not, `null` makes scene validation report it instead of crashing here.
        serde_json::to_string(&ser)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null)
    }

    /// Deserializes JSON into the concrete value of the registered type `entry`.
    pub fn from_json(&self, entry: &TypeEntry, value: &Value) -> Result<Box<dyn Reflect>, String> {
        let registration = self
            .types
            .get(entry.type_id)
            .ok_or_else(|| format!("`{}` is not in the type registry", entry.name))?;
        let dynamic = TypedReflectDeserializer::new(registration, &self.types)
            .deserialize(value)
            .map_err(|e| e.to_string())?;
        let mut value = entry
            .from_reflect(dynamic.as_ref())
            .ok_or_else(|| format!("value does not form a complete `{}`", entry.name))?;
        entry.check(value.as_mut())?;
        Ok(value)
    }

    /// Gives the registered type `name` a value rule, run on every value read from JSON
    /// (scene files, operations, scripts). False when `name` is not registered.
    pub fn set_check(&mut self, name: &str, check: CheckFn) -> bool {
        match self.entries.get_mut(name) {
            Some(entry) => {
                entry.check = Some(check);
                true
            }
            None => false,
        }
    }

    /// Deserializes JSON into `T`, registered under `name`. Errors name what is wrong: an
    /// unregistered name, a bad value, or `T` not being the type registered there.
    pub fn value_from_json<T: Reflect + TypePath>(&self, name: &str, value: &Value) -> Result<T, String> {
        let entry = self
            .get(name)
            .ok_or_else(|| format!("`{name}` is not registered"))?;
        downcast(self.from_json(entry, value)?)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_part_function_can_go_ahead_of_those_already_added() {
        fn split(_: &mut crate::scene::Scene, _: &mut Vec<crate::parts::Part>) {}
        fn join(
            _: &mut crate::scene::Scene,
            _: Vec<crate::parts::Part>,
            _: &crate::parts::PartMigrate,
        ) -> crate::error::Result<()> {
            Ok(())
        }
        let fns = |name| crate::parts::PartFns { name, split, join };
        let mut r = super::Registry::default();
        r.add_parts(fns("built-in"));
        r.add_parts_first(fns("game"));
        r.add_parts_first(fns("built-in"));
        let names: Vec<_> = r.parts().iter().map(|p| p.name).collect();
        assert_eq!(names, ["game", "built-in"]);
    }
}
