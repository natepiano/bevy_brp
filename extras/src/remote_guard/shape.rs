//! Check a reflected value without access to the world.

use bevy::reflect::PartialReflect;
use bevy::reflect::ReflectRef;
use bevy::reflect::TypeInfo;
use bevy::reflect::enums::VariantInfo;

#[derive(Clone, Copy)]
pub(super) enum Fields {
    Patch,
    Complete,
}

// The typed deserializer supplies the declared type for each child.
// A collection can grow and an enum can change variants. Both need complete new values.
pub(super) fn matches_type(info: &TypeInfo, value: &dyn PartialReflect, fields: Fields) -> bool {
    let child = |item: &dyn PartialReflect| {
        item.get_represented_type_info()
            .is_some_and(|ty| matches_type(ty, item, fields))
    };
    let length = |actual, expected| actual == expected || matches!(fields, Fields::Patch);
    match (info, value.reflect_ref()) {
        (TypeInfo::Struct(ty), ReflectRef::Struct(data)) => {
            length(data.field_len(), ty.field_len())
                && data.iter_fields().all(|(name, item)| {
                    ty.field(name).is_some_and(|field| {
                        field
                            .type_info()
                            .is_some_and(|ty| matches_type(ty, item, fields))
                    })
                })
        },
        (TypeInfo::Tuple(ty), ReflectRef::Tuple(data)) => {
            matches_sequence(ty.field_len(), data.field_len(), data.iter_fields(), child)
        },
        (TypeInfo::TupleStruct(ty), ReflectRef::TupleStruct(data)) => {
            matches_sequence(ty.field_len(), data.field_len(), data.iter_fields(), child)
        },
        (TypeInfo::Enum(ty), ReflectRef::Enum(data)) => match ty.variant(data.variant_name()) {
            Some(VariantInfo::Unit(_)) => data.field_len() == 0,
            Some(VariantInfo::Tuple(variant)) => {
                data.field_len() == variant.field_len()
                    && (0..variant.field_len()).all(|i| data.field_at(i).is_some_and(complete))
            },
            Some(VariantInfo::Struct(variant)) => variant
                .field_names()
                .iter()
                .all(|name| data.field(name).is_some_and(complete)),
            None => false,
        },
        (TypeInfo::List(_), ReflectRef::List(data)) => data.iter().all(complete),
        (TypeInfo::Array(ty), ReflectRef::Array(data)) => {
            matches_sequence(ty.capacity(), data.len(), data.iter(), child)
        },
        (TypeInfo::Map(_), ReflectRef::Map(data)) => data
            .iter()
            .all(|(key, item)| complete(key) && complete(item)),
        (TypeInfo::Set(_), ReflectRef::Set(data)) => data.iter().all(complete),
        (TypeInfo::Opaque(_), ReflectRef::Opaque(_)) => value
            .get_represented_type_info()
            .is_some_and(|ty| ty.type_id() == info.type_id()),
        _ => false,
    }
}

fn complete(value: &dyn PartialReflect) -> bool {
    value
        .get_represented_type_info()
        .is_some_and(|ty| matches_type(ty, value, Fields::Complete))
}

fn matches_sequence<'a>(
    expected: usize,
    actual: usize,
    mut values: impl Iterator<Item = &'a dyn PartialReflect>,
    child: impl FnMut(&'a dyn PartialReflect) -> bool,
) -> bool {
    actual == expected && values.all(child)
}
