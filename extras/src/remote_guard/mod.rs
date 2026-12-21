//! Check the preconditions of Bevy's infallible reflection and entity operations.
//! Bevy still handles the original request and reports its own parse and lookup errors.

use std::collections::HashSet;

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
use bevy::reflect::structs::DynamicStruct;
use bevy_remote::BrpError;
use bevy_remote::BrpResult;
use bevy_remote::RemoteMethodSystemId;
use bevy_remote::RemoteMethods;
use bevy_remote::builtin_methods as brp;
use brp::BrpObserveParams;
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
    guard(
        world,
        brp::BRP_WRITE_MESSAGE_METHOD,
        brp::process_remote_write_message_request,
        write_message,
    );
    guard(
        world,
        brp::BRP_TRIGGER_EVENT_METHOD,
        brp::process_remote_trigger_event_request,
        trigger_event,
    );
    guard(
        world,
        brp::BRP_SPAWN_ENTITY_METHOD,
        brp::process_remote_spawn_entity_request,
        spawn_entity,
    );
    guard(
        world,
        brp::BRP_INSERT_COMPONENTS_METHOD,
        brp::process_remote_insert_components_request,
        insert_components,
    );
    guard(
        world,
        brp::BRP_INSERT_RESOURCE_METHOD,
        brp::process_remote_insert_resources_request,
        insert_resource,
    );
    guard(
        world,
        brp::BRP_MUTATE_COMPONENTS_METHOD,
        brp::process_remote_mutate_components_request,
        mutate_component,
    );
    guard(
        world,
        brp::BRP_MUTATE_RESOURCE_METHOD,
        brp::process_remote_mutate_resources_request,
        mutate_resource,
    );
    guard(
        world,
        brp::BRP_REPARENT_ENTITIES_METHOD,
        brp::process_remote_reparent_entities_request,
        reparent_entities,
    );
    let name = brp::BRP_OBSERVE_METHOD;
    if let Some(method) = world.resource::<RemoteMethods>().get(name).copied() {
        let RemoteMethodSystemId::Watching(original) = method else {
            warn!("Keep the application's custom handler for {name}");
            return;
        };
        if !is_builtin(
            world,
            original,
            name,
            brp::process_remote_observe_watching_request,
        ) {
            return;
        }
        let id = world.register_system(
            move |input: In<Option<Value>>,
                  world: &mut World,
                  watches: Local<HashSet<(String, Entity)>>| {
                observe(input, world, watches, original)
            },
        );
        world
            .resource_mut::<RemoteMethods>()
            .insert(name, RemoteMethodSystemId::Watching(id));
    }
}

// Bevy exposes the system type only after removal. Use a temporary entity to preserve the ID.
fn is_builtin<O: 'static, M>(
    world: &mut World,
    id: SystemId<In<Option<Value>>, O>,
    name: &str,
    builtin: impl IntoSystem<In<Option<Value>>, O, M>,
) -> bool {
    let Ok(mut entity) = world.get_entity_mut(id.entity()) else {
        return false;
    };
    let Some(registered) = entity.take::<RegisteredSystem<In<Option<Value>>, O>>() else {
        return false;
    };
    let temporary = SystemId::<In<Option<Value>>, O>::from_entity(world.spawn(registered).id());
    let Ok(removed) = world.unregister_system(temporary) else {
        return false;
    };
    let original = removed.system();
    let matches = original.system_type() == builtin.system_type_id();
    // Plugin::build runs before handlers run, so resetting the initialization flag is safe.
    world
        .entity_mut(id.entity())
        .insert(RegisteredSystem::new(original));
    if !matches {
        warn!("Keep the application's custom handler for {name}");
    }
    matches
}

fn guard<M>(
    world: &mut World,
    name: &str,
    builtin: impl IntoSystem<In<Option<Value>>, BrpResult, M>,
    check: fn(Option<Value>, &mut World) -> BrpResult<()>,
) {
    if let Some(method) = world.resource::<RemoteMethods>().get(name).copied() {
        let RemoteMethodSystemId::Instant(original) = method else {
            warn!("Keep the application's custom handler for {name}");
            return;
        };
        if !is_builtin(world, original, name, builtin) {
            return;
        }
        let id = world.register_system(
            move |In(params): In<Option<Value>>, world: &mut World| -> BrpResult {
                check(params.clone(), world)?;
                world
                    .run_system_with(original, params)
                    .map_err(BrpError::internal)?
            },
        );
        world
            .resource_mut::<RemoteMethods>()
            .insert(name, RemoteMethodSystemId::Instant(id));
    }
}

fn write_message(input: Option<Value>, world: &mut World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpWriteMessageParams>(input) else {
        return Ok(());
    };
    check_payload::<ReflectMessage>(world, &request.message, request.value)?;
    Ok(())
}

fn trigger_event(input: Option<Value>, world: &mut World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpTriggerEventParams>(input) else {
        return Ok(());
    };
    check_payload::<ReflectEvent>(world, &request.event, request.value)?;
    Ok(())
}

fn check_payload<T: TypeData>(world: &World, name: &str, value: Option<Value>) -> BrpResult<()> {
    let registry = world.resource::<AppTypeRegistry>().read();
    let Some(registration) = registry.get_with_type_path(name) else {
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
        // Only the original handler can run a constructor with world access.
        return Ok(());
    } else {
        return Err(incomplete(name));
    };
    check_collections(registry, value.as_partial_reflect(), payload)?;
    value.try_apply(payload).map_err(|error| {
        brp_request::invalid_params(format!("{name} needs a complete `value`: {error}"))
    })
}

fn incomplete(name: &str) -> BrpError {
    brp_request::invalid_params(format!("{name} needs a complete `value`"))
}

fn spawn_entity(input: Option<Value>, world: &mut World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpSpawnEntityParams>(input) else {
        return Ok(());
    };
    check_components(world, request.components, true)?;
    Ok(())
}

fn insert_components(input: Option<Value>, world: &mut World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpInsertComponentsParams>(input) else {
        return Ok(());
    };
    check_components(
        world,
        request.components,
        world.get_entity(request.entity).is_ok(),
    )?;
    Ok(())
}

fn check_components(
    world: &World,
    components: impl IntoIterator<Item = (String, Value)>,
    can_insert: bool,
) -> BrpResult<()> {
    let registry = world.resource::<AppTypeRegistry>().read();
    // Bevy deserializes the entire batch before it constructs any component.
    let mut batch = Vec::new();
    let mut parse_failed = false;
    for (name, value) in components {
        let Some(registration) = registry.get_with_type_path(&name) else {
            parse_failed = true;
            continue;
        };
        match sets::deserialize(registration, &registry, &value) {
            Payload::Validated(payload) => batch.push((registration, payload)),
            Payload::BevyError => parse_failed = true,
            Payload::Rejected(error) => return Err(error),
        }
    }
    if parse_failed || !can_insert {
        return Ok(());
    }
    for (registration, payload) in batch {
        if registration.data::<ReflectComponent>().is_none()
            && registration.data::<ReflectBundle>().is_none()
        {
            return Err(brp_request::invalid_params(format!(
                "{} needs component or bundle reflection",
                registration.type_info().type_path()
            )));
        }
        check_construction(&registry, registration, payload.as_ref())?;
    }
    drop(registry);
    Ok(())
}

fn insert_resource(input: Option<Value>, world: &mut World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpInsertResourcesParams>(input) else {
        return Ok(());
    };
    let registered = world
        .resource::<AppTypeRegistry>()
        .read()
        .get_with_type_path(&request.resource)
        .is_some_and(|ty| world.components().get_id(ty.type_id()).is_some());
    check_components(world, [(request.resource, request.value)], registered)?;
    Ok(())
}

fn mutate_component(input: Option<Value>, world: &mut World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpMutateComponentsParams>(input) else {
        return Ok(());
    };
    let registry = world.resource::<AppTypeRegistry>().clone();
    let registry = registry.read();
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

fn mutate_resource(input: Option<Value>, world: &mut World) -> BrpResult<()> {
    let Ok(request) = brp::parse_some::<brp::BrpMutateResourcesParams>(input) else {
        return Ok(());
    };
    {
        let types = world.resource::<AppTypeRegistry>().clone();
        let registry = types.read();
        if let Some(registration) = registry.get_with_type_path(&request.resource)
            && registration.data::<ReflectResource>().is_some()
            && let Some(id) = world.components().get_id(registration.type_id())
            && let Some(entity) = world.resource_entities().get(id)
        {
            check_entity(world, entity)?;
            if let Some(descriptor) = world.components().get_descriptor(id) {
                check_mutable(&descriptor, &request.resource)?;
            }
            if let Some(component) = registration.data::<ReflectComponent>() {
                check_mutation(
                    &registry,
                    component,
                    world.entity(entity),
                    &request.path,
                    &request.value,
                )?;
            }
        }
    }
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

fn reparent_entities(input: Option<Value>, world: &mut World) -> BrpResult<()> {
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
    let Ok(BrpObserveParams {
        event,
        entity: Some(target),
    }) = brp::parse_some(input.0.clone())
    else {
        return world
            .run_system_with(original, input.0)
            .map_err(BrpError::internal)?;
    };
    let key = (event, target);
    if !watches.contains(&key)
        && world
            .resource::<AppTypeRegistry>()
            .read()
            .get_with_type_path(&key.0)
            .is_some_and(|registration| registration.data::<ReflectEvent>().is_some())
    {
        check_entity(world, target)?;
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
            Payload::Validated(payload) => check_collections(registry, field, payload.as_ref()),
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

// Existing fields accept partial updates. Only new elements need complete values.
fn check_collections(
    registry: &TypeRegistry,
    current: &dyn PartialReflect,
    patch: &dyn PartialReflect,
) -> BrpResult<()> {
    let check =
        |old: &dyn PartialReflect, new: &dyn PartialReflect| check_collections(registry, old, new);
    match (current.reflect_ref(), patch.reflect_ref()) {
        (ReflectRef::List(old), ReflectRef::List(new)) => {
            for (index, value) in new.iter().enumerate() {
                if let Some(item) = old.get(index) {
                    check(item, value)?;
                } else {
                    check_element(registry, value)?;
                }
            }
        },
        (ReflectRef::Map(old), ReflectRef::Map(new)) => {
            for (key, value) in new.iter() {
                check_element(registry, key)?;
                if let Some(item) = old.get(key) {
                    check(item, value)?;
                } else {
                    check_element(registry, value)?;
                }
            }
        },
        (ReflectRef::Set(_), ReflectRef::Set(new)) => {
            for value in new.iter() {
                check_element(registry, value)?;
            }
        },
        (ReflectRef::Struct(old), ReflectRef::Struct(new)) => {
            for (name, value) in new.iter_fields() {
                if let Some(item) = old.field(name) {
                    check(item, value)?;
                }
            }
        },
        (ReflectRef::Tuple(old), ReflectRef::Tuple(new)) => {
            for (item, value) in old.iter_fields().zip(new.iter_fields()) {
                check(item, value)?;
            }
        },
        (ReflectRef::TupleStruct(old), ReflectRef::TupleStruct(new)) => {
            for (item, value) in old.iter_fields().zip(new.iter_fields()) {
                check(item, value)?;
            }
        },
        (ReflectRef::Array(old), ReflectRef::Array(new)) => {
            for (item, value) in old.iter().zip(new.iter()) {
                check(item, value)?;
            }
        },
        (ReflectRef::Enum(old), ReflectRef::Enum(new))
            if old.variant_name() == new.variant_name() =>
        {
            for index in 0..new.field_len() {
                let item = match new.name_at(index) {
                    Some(name) => old.field(name),
                    None => old.field_at(index),
                };
                if let (Some(item), Some(value)) = (item, new.field_at(index)) {
                    check(item, value)?;
                }
            }
        },
        _ => {},
    }
    Ok(())
}
