//! Check the preconditions of Bevy's infallible reflection and entity operations.
//! Bevy still handles the original request and reports its own parse and lookup errors.

use std::collections::HashSet;
use std::iter::once_with;

use bevy::ecs::component::ComponentDescriptor;
use bevy::ecs::reflect::ReflectBundle;
use bevy::ecs::reflect::ReflectEvent;
use bevy::ecs::reflect::ReflectFromWorld;
use bevy::ecs::reflect::ReflectMessage;
use bevy::ecs::system::RegisteredSystem;
use bevy::ecs::system::SystemId;
use bevy::prelude::*;
use bevy::reflect::GetPath;
use bevy::reflect::PartialReflect;
use bevy::reflect::ReflectFromReflect;
use bevy::reflect::ReflectRef;
use bevy::reflect::TypeData;
use bevy::reflect::TypeRegistration;
use bevy::reflect::TypeRegistry;
use bevy::reflect::map::DynamicMap;
use bevy::reflect::map::Map;
use bevy::reflect::structs::DynamicStruct;
use bevy_remote::BrpError;
use bevy_remote::BrpResult;
use bevy_remote::RemoteMethodSystemId;
use bevy_remote::RemoteMethods;
use bevy_remote::builtin_methods as brp;
use serde::de::DeserializeOwned;
use serde_json::Value;

use self::sets::Payload;
use self::shape::Fields;
use self::shape::matches_type;
use crate::brp_request;

mod sets;
mod shape;
#[cfg(test)]
mod tests;

pub(super) fn install(world: &mut World) {
    if !world.contains_resource::<RemoteMethods>() {
        return;
    }
    instant(
        world,
        brp::BRP_WRITE_MESSAGE_METHOD,
        brp::process_remote_write_message_request,
        |input, world| {
            check_payload::<ReflectMessage, brp::BrpWriteMessageParams>(world, input, |request| {
                (request.message, request.value)
            })
        },
    );
    instant(
        world,
        brp::BRP_TRIGGER_EVENT_METHOD,
        brp::process_remote_trigger_event_request,
        |input, world| {
            check_payload::<ReflectEvent, brp::BrpTriggerEventParams>(world, input, |request| {
                (request.event, request.value)
            })
        },
    );
    instant(
        world,
        brp::BRP_SPAWN_ENTITY_METHOD,
        brp::process_remote_spawn_entity_request,
        spawn_entity,
    );
    instant(
        world,
        brp::BRP_INSERT_COMPONENTS_METHOD,
        brp::process_remote_insert_components_request,
        insert_components,
    );
    instant(
        world,
        brp::BRP_INSERT_RESOURCE_METHOD,
        brp::process_remote_insert_resources_request,
        insert_resources,
    );
    instant(
        world,
        brp::BRP_MUTATE_COMPONENTS_METHOD,
        brp::process_remote_mutate_components_request,
        mutate_components,
    );
    instant(
        world,
        brp::BRP_MUTATE_RESOURCE_METHOD,
        brp::process_remote_mutate_resources_request,
        mutate_resources,
    );
    instant(
        world,
        brp::BRP_REPARENT_ENTITIES_METHOD,
        brp::process_remote_reparent_entities_request,
        reparent_entities,
    );
    guard(
        world,
        brp::BRP_OBSERVE_METHOD,
        brp::process_remote_observe_watching_request,
        |method| match method {
            RemoteMethodSystemId::Watching(id) => MethodKind::Matching(id),
            RemoteMethodSystemId::Instant(_) => MethodKind::Different,
        },
        |world, original| {
            RemoteMethodSystemId::Watching(world.register_system(
                move |input: In<Option<Value>>,
                      world: &mut World,
                      watches: Local<HashSet<(String, Entity)>>| {
                    observe(input, world, watches, original)
                },
            ))
        },
    );
}

type HandlerId<O> = SystemId<In<Option<Value>>, O>;

enum MethodKind<O: 'static> {
    Matching(HandlerId<O>),
    Different,
}

enum Handler {
    Builtin,
    Custom,
    Unreadable,
}

// Bevy exposes the system type only after removal. Use a temporary entity to preserve the ID.
fn identify<O: 'static, M>(
    world: &mut World,
    id: HandlerId<O>,
    builtin: impl IntoSystem<In<Option<Value>>, O, M>,
) -> Handler {
    let Ok(mut entity) = world.get_entity_mut(id.entity()) else {
        return Handler::Unreadable;
    };
    let Some(registered) = entity.take::<RegisteredSystem<In<Option<Value>>, O>>() else {
        return Handler::Unreadable;
    };
    let temporary = HandlerId::<O>::from_entity(world.spawn(registered).id());
    let Ok(removed) = world.unregister_system(temporary) else {
        return Handler::Unreadable;
    };
    let original = removed.system();
    let kind = if original.system_type() == builtin.system_type_id() {
        Handler::Builtin
    } else {
        Handler::Custom
    };
    // Plugin::build runs before handlers run, so resetting the initialization flag is safe.
    world
        .entity_mut(id.entity())
        .insert(RegisteredSystem::new(original));
    kind
}

fn guard<O: 'static, M>(
    world: &mut World,
    name: &str,
    builtin: impl IntoSystem<In<Option<Value>>, O, M>,
    extract: impl FnOnce(RemoteMethodSystemId) -> MethodKind<O>,
    wrap: impl FnOnce(&mut World, HandlerId<O>) -> RemoteMethodSystemId,
) {
    let Some(method) = world.resource::<RemoteMethods>().get(name).copied() else {
        return;
    };
    if let MethodKind::Matching(original) = extract(method) {
        match identify(world, original, builtin) {
            Handler::Builtin => {
                let guarded = wrap(world, original);
                world.resource_mut::<RemoteMethods>().insert(name, guarded);
                return;
            },
            Handler::Unreadable => {
                warn!("Cannot inspect the handler for {name}");
                return;
            },
            Handler::Custom => {},
        }
    }
    warn!("Keep the application's custom handler for {name}");
}

fn instant<M>(
    world: &mut World,
    name: &str,
    builtin: impl IntoSystem<In<Option<Value>>, BrpResult, M>,
    check: fn(Option<Value>, &World) -> BrpResult<()>,
) {
    guard(
        world,
        name,
        builtin,
        |method| match method {
            RemoteMethodSystemId::Instant(id) => MethodKind::Matching(id),
            RemoteMethodSystemId::Watching(_) => MethodKind::Different,
        },
        |world, original| {
            RemoteMethodSystemId::Instant(world.register_system(
                move |In(params): In<Option<Value>>, world: &mut World| -> BrpResult {
                    check(params.clone(), world)?;
                    world
                        .run_system_with(original, params)
                        .map_err(BrpError::internal)?
                },
            ))
        },
    );
}

fn check_payload<T: TypeData, P: DeserializeOwned>(
    world: &World,
    input: Option<Value>,
    parts: impl FnOnce(P) -> (String, Option<Value>),
) -> BrpResult<()> {
    let Ok(request) = brp::parse_some(input) else {
        return Ok(());
    };
    let (name, value) = parts(request);
    let registry = world.resource::<AppTypeRegistry>().read();
    let Some(registration) = registry.get_with_type_path(&name) else {
        return Ok(());
    };
    if registration.data::<T>().is_none() {
        return Ok(());
    }
    let result = if let Some(value) = value {
        match sets::deserialize(registration, &registry, &value) {
            Payload::Validated(payload) => {
                check_construction(&registry, registration, payload.as_ref())
            },
            Payload::BevyError => Ok(()),
            Payload::Rejected(error) => Err(error),
        }
    } else {
        check_construction(&registry, registration, &DynamicStruct::default())
    };
    drop(registry);
    result
}

// Bevy tries these three constructors in order. A failed final attempt would panic.
fn check_construction(
    registry: &TypeRegistry,
    registration: &TypeRegistration,
    payload: &dyn PartialReflect,
) -> BrpResult<()> {
    if registration
        .data::<ReflectFromReflect>()
        .and_then(|constructor| constructor.from_reflect(payload))
        .is_some()
    {
        return Ok(());
    }
    let name = registration.type_info().type_path();
    let mut value = if let Some(default) = registration.data::<ReflectDefault>() {
        default.default()
    } else if registration.data::<ReflectFromWorld>().is_some()
        && matches_type(registration.type_info(), payload, Fields::Patch)
    {
        return match check_growth(registry, payload)? {
            ApplyCheck::BevyFails => Err(incomplete(name)),
            ApplyCheck::Valid | ApplyCheck::Unresolved => Ok(()),
        };
    } else if matches_type(registration.type_info(), payload, Fields::Complete) {
        return Err(brp_request::invalid_params(format!(
            "{name} needs a working FromReflect, ReflectDefault or ReflectFromWorld constructor"
        )));
    } else {
        return Err(incomplete(name));
    };
    match check_update(registry, value.as_partial_reflect(), payload)? {
        ApplyCheck::BevyFails => Err(incomplete(name)),
        // Even for unresolved steps, try_apply catches errors that make Bevy's apply panic.
        // It can panic only where Bevy would also panic.
        ApplyCheck::Valid | ApplyCheck::Unresolved => {
            value.try_apply(payload).map_err(|_| incomplete(name))
        },
    }
}

fn incomplete(name: &str) -> BrpError {
    brp_request::invalid_params(format!("{name} needs a complete `value`"))
}

fn spawn_entity(input: Option<Value>, world: &World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpSpawnEntityParams>(input) else {
        return Ok(());
    };
    check_batch(world, request.components, Target::Spawn)
}

fn insert_components(input: Option<Value>, world: &World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpInsertComponentsParams>(input) else {
        return Ok(());
    };
    check_batch(world, request.components, Target::Entity(request.entity))
}

fn insert_resources(input: Option<Value>, world: &World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpInsertResourcesParams>(input) else {
        return Ok(());
    };
    check_batch(world, [(request.resource, request.value)], Target::Resource)
}

enum Target {
    Spawn,
    Entity(Entity),
    Resource,
}

fn check_batch(
    world: &World,
    components: impl IntoIterator<Item = (String, Value)>,
    target: Target,
) -> BrpResult<()> {
    let registry = world.resource::<AppTypeRegistry>().read();
    // Bevy deserializes the entire batch before it constructs any component.
    let mut batch = Vec::new();
    for (name, value) in components {
        let Some(registration) = registry.get_with_type_path(&name) else {
            return Ok(());
        };
        match sets::deserialize(registration, &registry, &value) {
            Payload::Validated(payload) => batch.push((registration, payload)),
            Payload::BevyError => return Ok(()),
            Payload::Rejected(error) => return Err(error),
        }
    }
    if matches!(target, Target::Entity(entity) if world.get_entity(entity).is_err()) {
        return Ok(());
    }
    for (registration, payload) in batch {
        if matches!(target, Target::Resource)
            && world.components().get_id(registration.type_id()).is_none()
        {
            return Ok(());
        }
        if registration.data::<ReflectComponent>().is_none()
            && registration.data::<ReflectBundle>().is_none()
        {
            let role = match target {
                Target::Resource => "resource",
                Target::Spawn | Target::Entity(_) => "component or bundle",
            };
            return Err(brp_request::invalid_params(format!(
                "{} needs {role} reflection",
                registration.type_info().type_path()
            )));
        }
        check_construction(&registry, registration, payload.as_ref())?;
    }
    drop(registry);
    Ok(())
}

fn mutate_components(input: Option<Value>, world: &World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpMutateComponentsParams>(input) else {
        return Ok(());
    };
    let registry = world.resource::<AppTypeRegistry>().read();
    if let Some(registration) = registry.get_with_type_path(&request.component)
        && let Some(component) = registration.data::<ReflectComponent>()
    {
        check_entity(world, request.entity)?;
        let components = world.components();
        let id = components.get_id(registration.type_id());
        let info = id.and_then(|id| components.get_info(id));
        // Generated reflection returns None for a queued registration.
        // A custom accessor can return Some from another component.
        if info.is_none() && component.reflect(world.entity(request.entity)).is_none() {
            return Err(BrpError::component_error(format!(
                "Cannot reflect component `{}`",
                request.component
            )));
        }
        if let Some(descriptor) = id.and_then(|id| components.get_descriptor(id)) {
            check_mutable(&descriptor, &request.component)?;
        }
        check_mutation(
            &registry,
            component,
            world.entity(request.entity),
            &request.path,
            &request.value,
        )?;
    }
    drop(registry);
    Ok(())
}

fn mutate_resources(input: Option<Value>, world: &World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpMutateResourcesParams>(input) else {
        return Ok(());
    };
    let registry = world.resource::<AppTypeRegistry>().read();
    if let Some(registration) = registry.get_with_type_path(&request.resource)
        && registration.data::<ReflectResource>().is_some()
        && let Some(component) = registration.data::<ReflectComponent>()
        && let Some(id) = world.components().get_id(registration.type_id())
        && let Some(entity) = world.resource_entities().get(id)
    {
        check_entity(world, entity)?;
        if let Some(descriptor) = world.components().get_descriptor(id) {
            check_mutable(&descriptor, &request.resource)?;
        }
        check_mutation(
            &registry,
            component,
            world.entity(entity),
            &request.path,
            &request.value,
        )?;
    }
    drop(registry);
    Ok(())
}

fn check_mutable(descriptor: &ComponentDescriptor, name: &str) -> BrpResult<()> {
    if !descriptor.mutable() {
        return Err(brp_request::invalid_params(format!("{name} is immutable")));
    }
    Ok(())
}

fn check_entity(world: &World, entity: Entity) -> BrpResult<()> {
    world
        .get_entity(entity)
        .map(|_| ())
        .map_err(|_| BrpError::entity_not_found(entity))
}

fn reparent_entities(input: Option<Value>, world: &World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpReparentEntitiesParams>(input) else {
        return Ok(());
    };
    if let Some(parent) = request.parent {
        check_entity(world, parent)?;
        for child in request.entities {
            if child == parent {
                return Err(BrpError::self_reparent(child));
            }
            check_entity(world, child)?;
        }
    }
    Ok(())
}

// Bevy calls entity_mut only when it creates the observer. Later polls drain its buffer.
fn observe(
    input: In<Option<Value>>,
    world: &mut World,
    mut watches: Local<HashSet<(String, Entity)>>,
    original: SystemId<In<Option<Value>>, BrpResult<Option<Value>>>,
) -> BrpResult<Option<Value>> {
    let Some(key) = brp::parse_some::<brp::BrpObserveParams>(input.0.clone())
        .ok()
        .and_then(|request| request.entity.map(|target| (request.event, target)))
    else {
        return world
            .run_system_with(original, input.0)
            .map_err(BrpError::internal)?;
    };
    if !watches.contains(&key)
        && world
            .resource::<AppTypeRegistry>()
            .read()
            .get_with_type_path(&key.0)
            .is_some_and(|registration| registration.data::<ReflectEvent>().is_some())
    {
        check_entity(world, key.1)?;
    }
    let result = world
        .run_system_with(original, input.0)
        .map_err(BrpError::internal)??;
    watches.insert(key);
    Ok(result)
}

fn check_mutation(
    registry: &TypeRegistry,
    component: &ReflectComponent,
    entity: EntityRef,
    path: &str,
    value: &Value,
) -> BrpResult<()> {
    if let Some(current) = component.reflect(entity)
        && let Ok(field) = current.reflect_path(path)
        && let Some(ty) = registry.get_with_type_path(field.reflect_type_path())
    {
        match sets::deserialize(ty, registry, value) {
            Payload::Validated(payload) => {
                // The original handler reports ordinary errors from fallible application.
                check_update(registry, field, payload.as_ref()).map(|_| ())
            },
            Payload::BevyError => Ok(()),
            Payload::Rejected(error) => Err(error),
        }
    } else {
        Ok(())
    }
}

// Collection insertion uses FromReflect alone. It cannot use the world or a default.
fn check_element(registry: &TypeRegistry, element: &dyn PartialReflect) -> BrpResult<()> {
    let info = element
        .get_represented_type_info()
        .ok_or_else(|| incomplete(element.reflect_type_path()))?;
    let valid = match registry.get_type_data::<ReflectFromReflect>(info.type_id()) {
        Some(constructor) => constructor.from_reflect(element).is_some(),
        None => matches_type(info, element, Fields::Complete),
    };
    if valid {
        Ok(())
    } else {
        Err(incomplete(info.type_path()))
    }
}

enum ApplyCheck {
    Valid,
    BevyFails,
    Unresolved,
}

// A generated variant switch constructs the new fields, including their declared defaults.
// Use the concrete implementation on a copy. A dynamic enum has different switch rules.
fn variant_change(
    registry: &TypeRegistry,
    current: &dyn PartialReflect,
    patch: &dyn PartialReflect,
) -> ApplyCheck {
    if current.is_dynamic() {
        return ApplyCheck::Unresolved;
    }
    let copy = current.reflect_clone().ok().or_else(|| {
        let info = current.get_represented_type_info()?;
        registry
            .get_type_data::<ReflectFromReflect>(info.type_id())?
            .from_reflect(current)
    });
    let Some(mut copy) = copy else {
        return ApplyCheck::Unresolved;
    };
    if copy.try_apply(patch).is_err() {
        ApplyCheck::BevyFails
    } else {
        ApplyCheck::Valid
    }
}

// Dynamic lists, arrays and enums need a hash and self-equality on every converted leaf.
// Keep the leaves until the value converts. Bevy checks the key only at insertion.
enum KeyCheck {
    Ignore,
    Unsupported,
    Leaves(Vec<Box<dyn PartialReflect>>),
}

impl KeyCheck {
    fn check(self, key: &dyn PartialReflect) -> BrpResult<()> {
        let valid = match self {
            Self::Ignore => true,
            Self::Unsupported => false,
            Self::Leaves(leaves) => leaves.iter().all(|leaf| comparable(leaf.as_ref())),
        };
        if valid {
            Ok(())
        } else {
            Err(unhashable(key.reflect_type_path()))
        }
    }
}

fn comparable(key: &dyn PartialReflect) -> bool {
    key.reflect_partial_eq(key) == Some(true) && key.reflect_hash().is_some()
}

fn unhashable(name: &str) -> BrpError {
    brp_request::invalid_params(format!("{name} cannot be hashed or compared"))
}

enum MapKeys {
    Dynamic,
    Concrete,
}

fn map_conversion(registry: &TypeRegistry, map: &dyn Map) -> BrpResult<ApplyCheck> {
    let keys = match map.reflect_type_path().split('<').next() {
        Some("alloc::collections::BTreeMap") => MapKeys::Dynamic,
        Some(
            "std::collections::HashMap"
            | "bevy_platform::collections::HashMap"
            | "hashbrown::hash_map::HashMap"
            | "indexmap::IndexMap",
        ) => MapKeys::Concrete,
        _ if map.reflect_type_path() == DynamicMap::type_path() => MapKeys::Dynamic,
        _ => return Ok(ApplyCheck::Unresolved),
    };
    check_steps(map.iter().map(|(key, value)| {
        let mut converted = KeyCheck::Leaves(Vec::new());
        let key_result = match keys {
            MapKeys::Dynamic => check_conversion(registry, key, &mut converted)?,
            MapKeys::Concrete => {
                if let Some(constructor) = key
                    .get_represented_type_info()
                    .and_then(|info| registry.get_type_data::<ReflectFromReflect>(info.type_id()))
                {
                    let copy = constructor
                        .from_reflect(key)
                        .ok_or_else(|| incomplete(key.reflect_type_path()))?;
                    converted = KeyCheck::Leaves(vec![copy.into_partial_reflect()]);
                    ApplyCheck::Valid
                } else {
                    ApplyCheck::Unresolved
                }
            },
        };
        if matches!(key_result, ApplyCheck::BevyFails) {
            return Ok(ApplyCheck::BevyFails);
        }
        let value_result = check_conversion(registry, value, &mut KeyCheck::Ignore)?;
        match (key_result, &value_result) {
            (_, ApplyCheck::BevyFails) => Ok(ApplyCheck::BevyFails),
            (ApplyCheck::Unresolved, _) => Ok(ApplyCheck::Unresolved),
            _ => {
                converted.check(key)?;
                Ok(value_result)
            },
        }
    }))
}

fn check_conversion(
    registry: &TypeRegistry,
    value: &dyn PartialReflect,
    key: &mut KeyCheck,
) -> BrpResult<ApplyCheck> {
    let kind = value.reflect_ref();
    if matches!(
        kind,
        ReflectRef::Tuple(_)
            | ReflectRef::TupleStruct(_)
            | ReflectRef::Struct(_)
            | ReflectRef::Map(_)
            | ReflectRef::Set(_)
    ) {
        *key = KeyCheck::Unsupported;
    }
    let child = |item: &dyn PartialReflect| check_conversion(registry, item, key);
    match kind {
        ReflectRef::List(items) => check_steps(items.iter().map(child)),
        ReflectRef::Set(items) => check_steps(items.iter().map(child)),
        ReflectRef::Array(items) => check_steps(items.iter().map(child)),
        ReflectRef::Tuple(items) => check_steps(items.iter_fields().map(child)),
        ReflectRef::TupleStruct(items) => check_steps(items.iter_fields().map(child)),
        ReflectRef::Struct(items) => {
            check_steps(items.iter_fields().map(|(_, item)| item).map(child))
        },
        ReflectRef::Enum(items) => {
            check_steps(items.iter_fields().map(|field| field.value()).map(child))
        },
        other => {
            if let ReflectRef::Map(items) = other {
                return map_conversion(registry, items);
            }
            let ReflectRef::Opaque(leaf) = other else {
                // Dynamic functions have no reflected hash.
                *key = KeyCheck::Unsupported;
                return Ok(ApplyCheck::Valid);
            };
            let Ok(copy) = leaf.to_dynamic() else {
                return Ok(ApplyCheck::BevyFails);
            };
            if let KeyCheck::Leaves(leaves) = key {
                leaves.push(copy);
            }
            Ok(ApplyCheck::Valid)
        },
    }
}

// Both map arguments convert before insert_boxed constructs either one.
fn insertion<const N: usize>(
    registry: &TypeRegistry,
    values: [&dyn PartialReflect; N],
) -> BrpResult<ApplyCheck> {
    let result = check_steps(
        values
            .iter()
            .map(|value| check_conversion(registry, *value, &mut KeyCheck::Ignore)),
    )?;
    if !matches!(result, ApplyCheck::BevyFails) {
        for value in values {
            check_element(registry, value)?;
        }
    }
    Ok(result)
}

fn check_steps(steps: impl Iterator<Item = BrpResult<ApplyCheck>>) -> BrpResult<ApplyCheck> {
    let mut result = ApplyCheck::Valid;
    for step in steps {
        match step? {
            ApplyCheck::Valid => {},
            ApplyCheck::Unresolved => result = ApplyCheck::Unresolved,
            ApplyCheck::BevyFails => return Ok(ApplyCheck::BevyFails),
        }
    }
    Ok(result)
}

// Only Bevy can read the initial FromWorld value. Assume each collection can grow.
fn check_growth(registry: &TypeRegistry, patch: &dyn PartialReflect) -> BrpResult<ApplyCheck> {
    let child = |item: &dyn PartialReflect| check_growth(registry, item);
    match patch.reflect_ref() {
        ReflectRef::List(new) => check_steps(new.iter().map(|item| insertion(registry, [item]))),
        ReflectRef::Set(new) => check_steps(new.iter().map(|item| insertion(registry, [item]))),
        ReflectRef::Struct(new) => check_steps(new.iter_fields().map(|(_, item)| child(item))),
        ReflectRef::Tuple(new) => check_steps(new.iter_fields().map(child)),
        ReflectRef::TupleStruct(new) => check_steps(new.iter_fields().map(child)),
        ReflectRef::Array(new) => check_steps(new.iter().map(child)),
        ReflectRef::Enum(new) => check_steps(new.iter_fields().map(|field| {
            let result = child(field.value())?;
            if !matches!(result, ApplyCheck::BevyFails) {
                // A variant change constructs each field instead of updating it.
                check_element(registry, field.value())?;
            }
            Ok(result)
        })),
        other => {
            let ReflectRef::Map(new) = other else {
                return Ok(ApplyCheck::Valid);
            };
            check_steps(
                new.iter()
                    .map(|entry| insertion::<2>(registry, entry.into())),
            )
        },
    }
}

// After all updates, Bevy looks up each old key in the patch during retain.
// Only dynamic patches need a reflected hash for this lookup.
fn check_retain<'a>(
    patch: &dyn PartialReflect,
    held: impl Iterator<Item = &'a dyn PartialReflect>,
) -> BrpResult<ApplyCheck> {
    if patch.is_dynamic() {
        for key in held {
            if key.reflect_hash().is_none() {
                return Err(unhashable(key.reflect_type_path()));
            }
        }
    }
    Ok(ApplyCheck::Valid)
}

fn check_update(
    registry: &TypeRegistry,
    old: &dyn PartialReflect,
    patch: &dyn PartialReflect,
) -> BrpResult<ApplyCheck> {
    let check = |(item, value): (&dyn PartialReflect, &dyn PartialReflect)| {
        check_update(registry, item, value)
    };
    match (old.reflect_ref(), patch.reflect_ref()) {
        (ReflectRef::List(old), ReflectRef::List(new)) => check_steps(new.iter().enumerate().map(
            |(index, value)| match old.get(index) {
                Some(item) => check((item, value)),
                None => insertion(registry, [value]),
            },
        )),
        (ReflectRef::Map(old), ReflectRef::Map(new)) => {
            let entries = new.iter().map(|(key, value)| match old.get(key) {
                Some(item) => check((item, value)),
                None => insertion(registry, [key, value]),
            });
            check_steps(entries.chain(once_with(|| {
                check_retain(patch, old.iter().map(|(key, _)| key))
            })))
        },
        (ReflectRef::Set(old), ReflectRef::Set(new)) => {
            let additions = new
                .iter()
                .filter(|value| old.get(*value).is_none())
                .map(|value| insertion(registry, [value]));
            check_steps(additions.chain(once_with(|| check_retain(patch, old.iter()))))
        },
        (ReflectRef::Struct(old), ReflectRef::Struct(new)) => check_steps(
            new.iter_fields()
                .filter_map(|(name, value)| old.field(name).map(|item| check((item, value)))),
        ),
        (ReflectRef::Tuple(old), ReflectRef::Tuple(new)) => {
            check_steps(old.iter_fields().zip(new.iter_fields()).map(check))
        },
        (ReflectRef::TupleStruct(old), ReflectRef::TupleStruct(new)) => {
            check_steps(old.iter_fields().zip(new.iter_fields()).map(check))
        },
        (ReflectRef::Array(old), ReflectRef::Array(new)) => {
            check_steps(old.iter().zip(new.iter()).map(check))
        },
        (ReflectRef::Enum(old), ReflectRef::Enum(new))
            if old.variant_name() == new.variant_name() =>
        {
            check_steps(new.iter_fields().enumerate().filter_map(|(index, field)| {
                let item = match field.name() {
                    Some(name) => old.field(name),
                    None => old.field_at(index),
                }?;
                Some(check((item, field.value())))
            }))
        },
        (ReflectRef::Enum(old), ReflectRef::Enum(_)) => {
            Ok(variant_change(registry, old.as_partial_reflect(), patch))
        },
        _ => Ok(ApplyCheck::Valid),
    }
}
