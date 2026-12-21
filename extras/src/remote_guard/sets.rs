//! Check each set element before `DynamicSet` hashes it, including sets inside other fields.

use bevy::reflect::PartialReflect;
use bevy::reflect::ReflectDeserialize;
use bevy::reflect::ReflectFromReflect;
use bevy::reflect::TypeInfo;
use bevy::reflect::TypeRegistration;
use bevy::reflect::TypeRegistry;
use bevy::reflect::serde::ReflectDeserializeWithRegistry;
use bevy::reflect::serde::ReflectDeserializerProcessor;
use bevy::reflect::serde::TypedReflectDeserializer;
use bevy::reflect::set::DynamicSet;
use bevy::reflect::set::Set;
use bevy_remote::BrpError;
use serde::Deserialize;
use serde::de::DeserializeSeed;
use serde::de::Error;
use serde_json::Value;

use super::incomplete;

pub(super) enum Payload {
    Validated(Box<dyn PartialReflect>),
    BevyError,
    Rejected(BrpError),
}

struct SetGuard {
    failure: Payload,
}

// Return ordinary parse errors to the original handler. Never retry an unsafe set.
pub(super) fn deserialize(
    registration: &TypeRegistration,
    registry: &TypeRegistry,
    value: &Value,
) -> Payload {
    let mut guard = SetGuard {
        failure: Payload::BevyError,
    };
    let result = TypedReflectDeserializer::with_processor(registration, registry, &mut guard)
        .deserialize(value);
    result.map_or(guard.failure, Payload::Validated)
}

impl ReflectDeserializerProcessor for SetGuard {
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
        let TypeInfo::Set(info) = registration.type_info() else {
            return Ok(Err(deserializer));
        };
        let Some(element) = registry.get(info.value_ty().id()) else {
            return Ok(Err(deserializer));
        };
        let ty = element.type_info();
        let mut set = DynamicSet::default();
        for raw in Vec::<Value>::deserialize(deserializer)? {
            let item = TypedReflectDeserializer::with_processor(element, registry, self)
                .deserialize(&raw)
                .map_err(D::Error::custom)?;
            if item.reflect_hash().is_none() || item.reflect_partial_eq(item.as_ref()) != Some(true)
                // The hash table can compare elements with different hashes.
                || set.iter().any(|stored| item.reflect_partial_eq(stored).is_none())
            {
                self.failure = Payload::Rejected(incomplete(ty.type_path()));
                return Err(D::Error::custom("invalid set element"));
            }
            set.insert_boxed(item);
        }
        set.set_represented_type(Some(registration.type_info()));
        if let Some(value) = registration
            .data::<ReflectFromReflect>()
            .and_then(|constructor| constructor.from_reflect(&set))
        {
            return Ok(Ok(value));
        }
        Ok(Ok(Box::new(set)))
    }
}
