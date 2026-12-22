//! Check set elements and map keys before Bevy hashes them.

use std::fmt;
use std::fmt::Formatter;

use bevy::reflect::PartialReflect;
use bevy::reflect::ReflectDeserialize;
use bevy::reflect::ReflectFromReflect;
use bevy::reflect::TypeInfo;
use bevy::reflect::TypeRegistration;
use bevy::reflect::TypeRegistry;
use bevy::reflect::map::DynamicMap;
use bevy::reflect::map::Map;
use bevy::reflect::serde::ReflectDeserializeWithRegistry;
use bevy::reflect::serde::ReflectDeserializerProcessor;
use bevy::reflect::serde::TypedReflectDeserializer;
use bevy::reflect::set::DynamicSet;
use bevy::reflect::set::Set;
use bevy_remote::BrpError;
use serde::de::DeserializeSeed;
use serde::de::Error;
use serde::de::MapAccess;
use serde::de::SeqAccess;
use serde::de::Visitor;
use serde_json::Value;

use super::comparable;
use super::incomplete;
use super::shape;
use super::shape::Fields;
use super::unhashable;

pub(super) enum Payload {
    Validated(Box<dyn PartialReflect>),
    BevyError,
    Rejected(BrpError),
}

struct CollectionGuard {
    failure: Option<BrpError>,
}

// Return ordinary parse errors to the original handler.
pub(super) fn deserialize(
    registration: &TypeRegistration,
    registry: &TypeRegistry,
    value: &Value,
) -> Payload {
    let mut guard = CollectionGuard { failure: None };
    match TypedReflectDeserializer::with_processor(registration, registry, &mut guard)
        .deserialize(value)
    {
        Ok(payload) => Payload::Validated(payload),
        Err(_) => guard.failure.map_or(Payload::BevyError, Payload::Rejected),
    }
}

impl CollectionGuard {
    fn check_key<E: Error>(&mut self, ty: &TypeInfo, key: &dyn PartialReflect) -> Result<(), E> {
        if comparable(key) {
            return Ok(());
        }
        let name = ty.type_path();
        self.failure = Some(if shape::matches_type(ty, key, Fields::Complete) {
            unhashable(name)
        } else {
            incomplete(name)
        });
        Err(E::custom("invalid set element or map key"))
    }
}

impl ReflectDeserializerProcessor for CollectionGuard {
    fn try_deserialize<'de, D: serde::Deserializer<'de>>(
        &mut self,
        registration: &TypeRegistration,
        registry: &TypeRegistry,
        deserializer: D,
    ) -> Result<Result<Box<dyn PartialReflect>, D>, D::Error> {
        if registration.data::<ReflectDeserialize>().is_some()
            || registration
                .data::<ReflectDeserializeWithRegistry>()
                .is_some()
        {
            return Ok(Err(deserializer));
        }
        let collection: Box<dyn PartialReflect> = match registration.type_info() {
            TypeInfo::Set(info) => {
                let Some(element) = registry.get(info.value_ty().id()) else {
                    return Ok(Err(deserializer));
                };
                let mut set = deserializer.deserialize_seq(SetVisitor {
                    guard: self,
                    registry,
                    element,
                })?;
                set.set_represented_type(Some(registration.type_info()));
                Box::new(set)
            },
            TypeInfo::Map(info) => {
                let (Some(key), Some(value)) = (
                    registry.get(info.key_ty().id()),
                    registry.get(info.value_ty().id()),
                ) else {
                    return Ok(Err(deserializer));
                };
                let mut map = deserializer.deserialize_map(MapVisitor {
                    guard: self,
                    registry,
                    key,
                    value,
                })?;
                map.set_represented_type(Some(registration.type_info()));
                Box::new(map)
            },
            _ => return Ok(Err(deserializer)),
        };
        if let Some(value) = registration
            .data::<ReflectFromReflect>()
            .and_then(|constructor| constructor.from_reflect(collection.as_ref()))
        {
            return Ok(Ok(value));
        }
        Ok(Ok(collection))
    }
}

struct SetVisitor<'a> {
    guard:    &'a mut CollectionGuard,
    registry: &'a TypeRegistry,
    element:  &'a TypeRegistration,
}

impl<'de> Visitor<'de> for SetVisitor<'_> {
    type Value = DynamicSet;

    fn expecting(&self, formatter: &mut Formatter) -> fmt::Result {
        formatter.write_str("a reflected set")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> Result<DynamicSet, A::Error> {
        let mut set = DynamicSet::default();
        while let Some(item) = input.next_element_seed(TypedReflectDeserializer::with_processor(
            self.element,
            self.registry,
            self.guard,
        ))? {
            self.guard
                .check_key(self.element.type_info(), item.as_ref())?;
            set.insert_boxed(item);
        }
        Ok(set)
    }
}

// Use the original key deserializer so JSON can decode numeric keys.
struct MapVisitor<'a> {
    guard:    &'a mut CollectionGuard,
    registry: &'a TypeRegistry,
    key:      &'a TypeRegistration,
    value:    &'a TypeRegistration,
}

impl<'de> Visitor<'de> for MapVisitor<'_> {
    type Value = DynamicMap;

    fn expecting(&self, formatter: &mut Formatter) -> fmt::Result {
        formatter.write_str("a reflected map")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<DynamicMap, A::Error> {
        let mut map = DynamicMap::default();
        while let Some(key) = input.next_key_seed(TypedReflectDeserializer::with_processor(
            self.key,
            self.registry,
            self.guard,
        ))? {
            let value = input.next_value_seed(TypedReflectDeserializer::with_processor(
                self.value,
                self.registry,
                self.guard,
            ))?;
            self.guard.check_key(self.key.type_info(), key.as_ref())?;
            map.insert_boxed(key, value);
        }
        Ok(map)
    }
}
