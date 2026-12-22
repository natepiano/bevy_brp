//! Exercise the methods that the extras plugin installs without starting an HTTP server.

use std::any::TypeId;
use std::borrow::Cow;
use std::collections::HashMap;

use bevy::diagnostic::FrameCountPlugin;
use bevy::ecs::reflect::ReflectComponentFns;
use bevy::input::InputPlugin;
use bevy::time::TimePlugin;
use bevy::window::ExitCondition;
use bevy::window::FileDragAndDrop;
use bevy::window::WindowPlugin;
use bevy_remote::RemoteMethods;
use bevy_remote::error_codes::COMPONENT_ERROR;
use bevy_remote::error_codes::ENTITY_NOT_FOUND;
use bevy_remote::error_codes::INVALID_PARAMS;
use bevy_remote::error_codes::RESOURCE_ERROR;
use serde_json::json;

use super::*;

#[derive(Event, Reflect)]
#[reflect(Event)]
struct SelectFile {
    index: u32,
}

#[derive(Component, Reflect)]
#[reflect(Component)]
struct Position {
    x: i32,
}

#[derive(Resource, Reflect)]
#[reflect(Resource)]
#[component(immutable)]
struct Limit {
    count: u32,
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((
        TimePlugin,
        FrameCountPlugin,
        InputPlugin,
        WindowPlugin {
            primary_window: None,
            exit_condition: ExitCondition::DontExit,
            ..default()
        },
    ));
    app.add_plugins(bevy_remote::RemotePlugin::default());
    install(app.world_mut());
    app.register_type::<FileDragAndDrop>()
        .register_type::<SelectFile>()
        .register_type::<Position>()
        .register_type::<Limit>()
        .insert_resource(Limit { count: 1 });
    app
}

fn call(app: &mut App, name: &str, params: Value) -> Result<BrpResult, String> {
    let method = app
        .world()
        .resource::<RemoteMethods>()
        .get(name)
        .copied()
        .ok_or_else(|| format!("Missing method {name}"))?;
    match method {
        RemoteMethodSystemId::Instant(id) => app
            .world_mut()
            .run_system_with(id, Some(params))
            .map_err(|error| error.to_string()),
        RemoteMethodSystemId::Watching(id) => app
            .world_mut()
            .run_system_with(id, Some(params))
            .map(|result| result.map(Value::from))
            .map_err(|error| error.to_string()),
    }
}

fn assert_incomplete(result: BrpResult, name: &str) {
    assert!(
        matches!(&result, Err(error) if error.code == INVALID_PARAMS
        && error.message.contains(name) && error.message.contains("complete `value`")),
        "{result:?}"
    );
}

#[test]
fn file_drop_requires_a_value_and_the_next_message_arrives() -> Result<(), String> {
    let mut app = app();
    let window = app.world_mut().spawn_empty().id();
    let name = FileDragAndDrop::type_path();
    let method = brp::BRP_WRITE_MESSAGE_METHOD;
    assert_incomplete(call(&mut app, method, json!({"message": name}))?, name);
    app.update();
    let drop = FileDragAndDrop::DroppedFile {
        window,
        path_buf: "drawing.png".into(),
    };
    let result = call(&mut app, method, json!({"message": name, "value": drop}))?;
    assert_eq!(result, Ok(Value::Null));
    let mut messages = app.world_mut().resource_mut::<Messages<FileDragAndDrop>>();
    assert_eq!(messages.drain().collect::<Vec<_>>(), [drop]);
    Ok(())
}

#[test]
fn event_requires_its_fields() -> Result<(), String> {
    let mut app = app();
    app.init_resource::<Sequence>();
    app.add_observer(|event: On<SelectFile>, mut received: ResMut<Sequence>| {
        received.0 = event.index;
    });
    let name = SelectFile::type_path();
    for params in [json!({"event": name}), json!({"event": name, "value": {}})] {
        assert_incomplete(call(&mut app, brp::BRP_TRIGGER_EVENT_METHOD, params)?, name);
    }
    assert_eq!(
        call(
            &mut app,
            brp::BRP_TRIGGER_EVENT_METHOD,
            json!({"event": name, "value":{"index": 1}})
        )?,
        Ok(Value::Null)
    );
    assert_eq!(app.world().resource::<Sequence>().0, 1);
    Ok(())
}

#[test]
fn bevy_reports_unknown_types_wrong_roles_and_malformed_values() -> Result<(), String> {
    let mut app = app();
    for params in [
        json!({"message": "unknown"}),
        json!({"message": Position::type_path()}),
        json!({"message": FileDragAndDrop::type_path(), "value": false}),
    ] {
        let expected =
            brp::process_remote_write_message_request(In(Some(params.clone())), app.world_mut());
        assert!(expected.is_err());
        assert_eq!(
            call(&mut app, brp::BRP_WRITE_MESSAGE_METHOD, params)?,
            expected
        );
    }
    Ok(())
}

fn assert_unhashable(result: BrpResult, name: &str) {
    assert_eq!(
        result,
        Err(brp_request::invalid_params(format!(
            "{name} cannot be hashed or compared"
        )))
    );
}

#[derive(Event, Reflect)]
#[reflect(Event, from_reflect = false)]
struct NoConstructor {
    index: u32,
}

#[test]
fn a_complete_event_without_a_constructor_reports_the_missing_traits() -> Result<(), String> {
    let mut app = app();
    app.register_type::<NoConstructor>();
    let name = NoConstructor::type_path();
    let params = json!({"event":name, "value":{"index":1}});
    assert_eq!(
        call(&mut app, brp::BRP_TRIGGER_EVENT_METHOD, params)?,
        Err(brp_request::invalid_params(format!(
            "{name} needs a working FromReflect, ReflectDefault or ReflectFromWorld constructor"
        )))
    );
    Ok(())
}

#[derive(Resource, Reflect)]
struct UnreflectedResource {
    count: u32,
}

#[test]
fn insert_reports_missing_resource_reflection() -> Result<(), String> {
    let mut app = app();
    app.register_type::<UnreflectedResource>()
        .insert_resource(UnreflectedResource { count: 1 });
    let name = UnreflectedResource::type_path();
    let params = json!({"resource":name,"value":{"count":2}});
    assert_eq!(
        call(&mut app, brp::BRP_INSERT_RESOURCE_METHOD, params)?,
        Err(brp_request::invalid_params(format!(
            "{name} needs resource reflection"
        )))
    );
    assert_eq!(app.world().resource::<UnreflectedResource>().count, 1);
    Ok(())
}

#[derive(Bundle, Reflect)]
#[reflect(Bundle)]
struct Placement {
    position: Position,
}

#[test]
fn spawn_inserts_a_bundle_and_insert_updates_its_component() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Placement>();
    let spawn = json!({"components":{(Placement::type_path()):{"position":{"x":4}}}});
    let response =
        call(&mut app, brp::BRP_SPAWN_ENTITY_METHOD, spawn)?.map_err(|error| error.message)?;
    let entity = serde_json::from_value::<Entity>(response["entity"].clone())
        .map_err(|error| error.to_string())?;
    assert!(matches!(
        app.world().get::<Position>(entity),
        Some(Position { x: 4 })
    ));
    let insert = json!({"entity":entity,"components":{(Position::type_path()):{"x":7}}});
    assert_eq!(
        call(&mut app, brp::BRP_INSERT_COMPONENTS_METHOD, insert)?,
        Ok(Value::Null)
    );
    assert!(matches!(
        app.world().get::<Position>(entity),
        Some(Position { x: 7 })
    ));
    Ok(())
}

#[test]
fn insert_replaces_a_resource() -> Result<(), String> {
    let mut app = app();
    let params = json!({"resource":Limit::type_path(),"value":{"count":8}});
    assert_eq!(
        call(&mut app, brp::BRP_INSERT_RESOURCE_METHOD, params)?,
        Ok(Value::Null)
    );
    assert_eq!(app.world().resource::<Limit>().count, 8);
    Ok(())
}

#[test]
fn reparent_moves_a_child_and_null_removes_the_parent() -> Result<(), String> {
    let mut app = app();
    let first = app.world_mut().spawn_empty().id();
    let second = app.world_mut().spawn_empty().id();
    let child = app.world_mut().spawn(ChildOf(first)).id();
    let method = brp::BRP_REPARENT_ENTITIES_METHOD;
    let move_child = json!({"parent":second,"entities":[child]});
    assert_eq!(call(&mut app, method, move_child)?, Ok(Value::Null));
    assert_eq!(
        app.world().get::<ChildOf>(child).map(ChildOf::parent),
        Some(second)
    );
    let invalid = json!({"parent":second,"entities":[second]});
    assert_eq!(
        call(&mut app, method, invalid)?,
        Err(BrpError::self_reparent(second))
    );
    let detach = json!({"parent":null,"entities":[child]});
    assert_eq!(call(&mut app, method, detach)?, Ok(Value::Null));
    assert!(app.world().get::<ChildOf>(child).is_none());
    Ok(())
}

#[derive(Reflect, Default)]
enum Mode {
    #[default]
    Off,
    On {
        level: u32,
    },
    Automatic {
        #[reflect(default)]
        level: u32,
    },
}

#[derive(Component, Reflect, Default)]
#[reflect(Component, Default)]
struct Settings {
    mode: Mode,
    gain: u32,
}

#[test]
fn partial_settings_use_defaults_and_an_invalid_variant_keeps_the_settings() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Settings>();
    let entity = app.world_mut().spawn_empty().id();
    let method = brp::BRP_INSERT_COMPONENTS_METHOD;
    let request =
        |value: Value| json!({"entity":entity,"components":{(Settings::type_path()):value}});
    assert_eq!(
        call(&mut app, method, request(json!({"gain":4})))?,
        Ok(Value::Null)
    );
    assert!(matches!(
        app.world().get::<Settings>(entity),
        Some(Settings {
            mode: Mode::Off,
            gain: 4,
        })
    ));
    assert!(call(&mut app, method, request(json!({"mode":{"Unknown":{}}})))?.is_err());
    assert!(matches!(
        app.world().get::<Settings>(entity),
        Some(Settings {
            mode: Mode::Off,
            gain: 4,
        })
    ));
    Ok(())
}

#[derive(Event, Reflect, Default)]
#[reflect(Event, Default, from_reflect = false)]
struct ChangeMode {
    mode:   Mode,
    offset: u32,
}

#[test]
fn reflected_default_accepts_a_partial_event_and_rejects_an_incomplete_variant()
-> Result<(), String> {
    let mut app = app();
    app.register_type::<ChangeMode>()
        .init_resource::<Sequence>();
    app.add_observer(|event: On<ChangeMode>, mut received: ResMut<Sequence>| {
        if let Mode::On { level } = &event.mode {
            received.0 += *level + event.offset;
        }
    });
    let name = ChangeMode::type_path();
    let method = brp::BRP_TRIGGER_EVENT_METHOD;
    let request = |fields: Value| json!({"event":name,"value":{"mode":{"On":fields}}});
    assert_eq!(
        call(&mut app, method, request(json!({"level":7})))?,
        Ok(Value::Null)
    );
    assert_eq!(app.world().resource::<Sequence>().0, 7);
    assert_eq!(
        call(&mut app, method, request(json!({})))?,
        Err(brp_request::invalid_params(format!(
            "{name} needs a complete `value`"
        )))
    );
    assert_eq!(app.world().resource::<Sequence>().0, 7);
    Ok(())
}

#[derive(Reflect, Hash, PartialEq, Eq)]
struct Id(u32);

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
struct Index {
    entries:   HashMap<Id, u32>,
    positions: HashMap<u32, Position>,
}

#[derive(Component, Reflect)]
#[reflect(Component)]
struct OtherIndex {
    entries: HashMap<Id, u32>,
}

#[test]
fn spawn_preserves_the_first_component_parse_error_before_a_later_key_error() -> Result<(), String>
{
    let mut app = app();
    app.register_type::<Index>().register_type::<OtherIndex>();
    let mut params = json!({"components":{
        (Index::type_path()): {"entries":{"5":1}},
        (OtherIndex::type_path()): {"entries":{"5":1}}
    }});
    // Bevy uses a fixed hash map order that can differ from the JSON order.
    let parsed = brp::parse_some::<brp::BrpSpawnEntityParams>(Some(params.clone()))
        .map_err(|error| error.message)?;
    let first = parsed
        .components
        .keys()
        .next()
        .ok_or("Missing first component")?;
    params["components"][first]["entries"]["5"] = json!("invalid");
    let expected =
        brp::process_remote_spawn_entity_request(In(Some(params.clone())), app.world_mut());
    assert!(
        matches!(&expected, Err(error) if error.code == COMPONENT_ERROR
        && error.message.contains(first) && error.message.contains("u32")),
        "{expected:?}"
    );
    assert_eq!(
        call(&mut app, brp::BRP_SPAWN_ENTITY_METHOD, params.clone())?,
        expected
    );
    for (name, value) in params["components"]
        .as_object_mut()
        .ok_or("Missing batch")?
    {
        value["entries"]["5"] = if name == first {
            json!(1)
        } else {
            json!("invalid")
        };
    }
    assert_unhashable(
        call(&mut app, brp::BRP_SPAWN_ENTITY_METHOD, params)?,
        Id::type_path(),
    );
    Ok(())
}

#[test]
fn an_invalid_map_value_preserves_bevys_error_before_the_key_check() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Index>();
    let entity = app.world_mut().spawn(Index::default()).id();
    let params = json!({
        "component": Index::type_path(),
        "entity": entity,
        "path": "entries",
        "value": {"5":"invalid"}
    });
    let expected =
        brp::process_remote_mutate_components_request(In(Some(params.clone())), app.world_mut());
    assert!(
        matches!(&expected, Err(error) if error.code == COMPONENT_ERROR && error.message.contains("u32")),
        "{expected:?}"
    );
    assert_eq!(
        call(&mut app, brp::BRP_MUTATE_COMPONENTS_METHOD, params)?,
        expected
    );
    Ok(())
}

#[test]
fn a_map_key_without_reflected_hash_returns_an_error_and_the_next_request_runs()
-> Result<(), String> {
    let mut app = app();
    app.register_type::<Index>();
    let entity = app.world_mut().spawn(Index::default()).id();
    let method = brp::BRP_MUTATE_COMPONENTS_METHOD;
    let request = |path: &str, value: Value| json!({"component":Index::type_path(),"entity":entity,"path":path,"value":value});
    assert_unhashable(
        call(&mut app, method, request("entries", json!({"5":1})))?,
        Id::type_path(),
    );
    assert_unhashable(
        call(
            &mut app,
            method,
            request("entries", json!({"5":1,"6":"invalid"})),
        )?,
        Id::type_path(),
    );
    app.update();
    assert_incomplete(
        call(&mut app, method, request("positions", json!({"5":{}})))?,
        Position::type_path(),
    );
    for value in [json!({"5":{"x":9}}), json!({"5":{}})] {
        assert_eq!(
            call(&mut app, method, request("positions", value))?,
            Ok(Value::Null)
        );
    }
    assert_eq!(
        call(
            &mut app,
            method,
            request("positions", json!({"5":{},"6":{"x":3}}))
        )?,
        Ok(Value::Null)
    );
    let index = app.world().get::<Index>(entity).ok_or("Missing index")?;
    assert!(index.positions.contains_key(&6));
    assert_eq!(
        call(&mut app, method, request("positions", json!({"5":{}})))?,
        Ok(Value::Null)
    );
    let index = app.world().get::<Index>(entity).ok_or("Missing index")?;
    assert!(index.entries.is_empty());
    assert!(matches!(index.positions.get(&5), Some(Position { x: 9 })));
    assert!(!index.positions.contains_key(&6));
    Ok(())
}

#[derive(Reflect, Hash, PartialEq, Eq)]
struct Label(String);

#[derive(Reflect, Hash, PartialEq, Eq)]
enum Slot {
    Main,
    Named(Label),
}

#[derive(Reflect)]
struct Selection {
    active: HashSet<Slot>,
    count:  u32,
}

#[derive(Resource, Reflect)]
#[reflect(Resource)]
struct Slots {
    items:     HashMap<Slot, Position>,
    selection: Selection,
}

#[test]
fn dynamic_patches_reject_held_keys_without_reflected_hashes_and_the_next_request_runs()
-> Result<(), String> {
    let mut app = app();
    let named = || Slot::Named(Label("a".into()));
    app.register_type::<Slots>().insert_resource(Slots {
        items:     HashMap::from([
            (Slot::Main, Position { x: 1 }),
            (named(), Position { x: 2 }),
        ]),
        selection: Selection {
            active: HashSet::from([Slot::Main, named()]),
            count:  2,
        },
    });
    // A partial parent alone cannot keep a complete set dynamic.
    app.world()
        .resource::<AppTypeRegistry>()
        .write()
        .overwrite_registration(TypeRegistration::of::<HashSet<Slot>>());
    let method = brp::BRP_MUTATE_RESOURCE_METHOD;
    let request =
        |path: &str, value: Value| json!({"resource":Slots::type_path(),"path":path,"value":value});
    for params in [
        request("items", json!({"Main":{}})),
        request("selection", json!({"active":["Main"]})),
    ] {
        assert_unhashable(call(&mut app, method, params)?, Slot::type_path());
        let slots = app.world().resource::<Slots>();
        assert!(slots.items.contains_key(&named()));
        assert!(slots.selection.active.contains(&named()));
    }
    app.update();
    let concrete = request("items", json!({"Main":{"x":7}}));
    assert_eq!(call(&mut app, method, concrete)?, Ok(Value::Null));
    let slots = app.world().resource::<Slots>();
    assert!(matches!(
        slots.items.get(&Slot::Main),
        Some(Position { x: 7 })
    ));
    assert!(!slots.items.contains_key(&named()));
    Ok(())
}

#[test]
fn spawn_rejects_partial_components_before_creating_an_entity() -> Result<(), String> {
    let mut app = app();
    let name = Position::type_path();
    let before = app.world().entity_count();
    assert_incomplete(
        call(
            &mut app,
            brp::BRP_SPAWN_ENTITY_METHOD,
            json!({"components":{(name): {}}}),
        )?,
        name,
    );
    assert_eq!(app.world().entity_count(), before);
    Ok(())
}

#[test]
fn insert_rejects_partial_components_and_non_components() -> Result<(), String> {
    let mut app = app();
    let entity = app.world_mut().spawn_empty().id();
    let name = Position::type_path();
    let method = brp::BRP_INSERT_COMPONENTS_METHOD;
    assert_incomplete(
        call(
            &mut app,
            method,
            json!({"entity":entity,"components":{(name):{}}}),
        )?,
        name,
    );
    let result = call(
        &mut app,
        method,
        json!({"entity":entity,"components":{(u32::type_path()):1}}),
    )?;
    assert!(matches!(result, Err(error) if error.code == INVALID_PARAMS));
    assert!(app.world().get::<Position>(entity).is_none());
    Ok(())
}

#[test]
fn insert_preserves_the_resource_on_incomplete_input() -> Result<(), String> {
    let mut app = app();
    let name = Limit::type_path();
    assert_incomplete(
        call(
            &mut app,
            brp::BRP_INSERT_RESOURCE_METHOD,
            json!({"resource":name,"value":{}}),
        )?,
        name,
    );
    assert_eq!(app.world().resource::<Limit>().count, 1);
    Ok(())
}

#[test]
fn component_mutation_requires_a_live_entity() -> Result<(), String> {
    let mut app = app();
    let request = json!({"entity":Entity::PLACEHOLDER,"component":Position::type_path(),"path":"x","value":2});
    assert_eq!(
        call(&mut app, brp::BRP_MUTATE_COMPONENTS_METHOD, request)?,
        Err(BrpError::entity_not_found(Entity::PLACEHOLDER))
    );
    Ok(())
}

#[derive(Resource, Reflect)]
#[component(immutable)]
struct ReadOnlyCount {
    count: u32,
}

#[test]
fn resource_mutation_preserves_missing_component_reflection_before_mutability() -> Result<(), String>
{
    let mut app = app();
    app.register_type::<ReadOnlyCount>()
        .insert_resource(ReadOnlyCount { count: 1 });
    // Insert only the resource marker to simulate an incomplete custom registration.
    app.world()
        .resource::<AppTypeRegistry>()
        .write()
        .get_mut(TypeId::of::<ReadOnlyCount>())
        .ok_or("Missing resource registration")?
        .insert(ReflectResource);
    let params = json!({"resource":ReadOnlyCount::type_path(),"path":"count","value":2});
    let expected =
        brp::process_remote_mutate_resources_request(In(Some(params.clone())), app.world_mut());
    assert!(
        matches!(&expected, Err(error) if error.code == COMPONENT_ERROR
        && error.message.contains("isn't reflectable")),
        "{expected:?}"
    );
    assert_eq!(
        call(&mut app, brp::BRP_MUTATE_RESOURCE_METHOD, params)?,
        expected
    );
    assert_eq!(app.world().resource::<ReadOnlyCount>().count, 1);
    Ok(())
}

#[test]
fn mutation_respects_immutable_components_and_resources() -> Result<(), String> {
    let mut app = app();
    let entity = app.world_mut().spawn_empty().id();
    let name = Limit::type_path();
    for (method, request) in [
        (
            brp::BRP_MUTATE_COMPONENTS_METHOD,
            json!({"entity":entity,"component":name,"path":"count","value":2}),
        ),
        (
            brp::BRP_MUTATE_RESOURCE_METHOD,
            json!({"resource":name,"path":"count","value":2}),
        ),
    ] {
        let result = call(&mut app, method, request)?;
        assert!(
            matches!(&result, Err(error) if error.code == INVALID_PARAMS && error.message.contains("immutable")),
            "{result:?}"
        );
    }
    Ok(())
}

#[test]
fn reparent_checks_all_children_before_moving_any() -> Result<(), String> {
    let mut app = app();
    let parent = app.world_mut().spawn_empty().id();
    let child = app.world_mut().spawn_empty().id();
    let request = json!({"parent":parent,"entities":[child,Entity::PLACEHOLDER]});
    let result = call(&mut app, brp::BRP_REPARENT_ENTITIES_METHOD, request)?;
    assert!(matches!(result, Err(error) if error.code == ENTITY_NOT_FOUND));
    assert!(app.world().get::<ChildOf>(child).is_none());
    Ok(())
}

#[test]
fn observe_requires_a_live_target() -> Result<(), String> {
    let mut app = app();
    let request = json!({"event": SelectFile::type_path(), "entity": Entity::PLACEHOLDER});
    assert_eq!(
        call(&mut app, brp::BRP_OBSERVE_METHOD, request)?,
        Err(BrpError::entity_not_found(Entity::PLACEHOLDER))
    );
    Ok(())
}

#[test]
fn extras_keeps_the_application_message_handler() -> Result<(), String> {
    let mut app = App::new();
    let method = brp::BRP_WRITE_MESSAGE_METHOD;
    app.add_plugins(
        bevy_remote::RemotePlugin::default()
            .with_method_main(method, |In(params): In<Option<Value>>| {
                Ok(Value::from(params))
            }),
    );
    install(app.world_mut());
    let params = json!({"message":FileDragAndDrop::type_path()});
    assert_eq!(call(&mut app, method, params.clone())?, Ok(params));
    Ok(())
}

#[derive(Event, Reflect)]
#[reflect(Event, FromWorld)]
enum Choice {
    Empty,
    Item { index: u32 },
}

impl FromWorld for Choice {
    fn from_world(_: &mut World) -> Self { Self::Empty }
}

#[test]
fn an_enum_with_only_from_world_requires_all_fields_of_the_requested_variant() -> Result<(), String>
{
    let mut app = app();
    app.register_type::<Choice>();
    let name = Choice::type_path();
    let params = json!({"event":name, "value":{"Item":{}}});
    assert_incomplete(call(&mut app, brp::BRP_TRIGGER_EVENT_METHOD, params)?, name);
    Ok(())
}

#[derive(EntityEvent, Reflect)]
#[reflect(Event)]
struct Selected {
    entity: Entity,
    index:  u32,
}

#[test]
fn an_entity_watch_delivers_buffered_events_after_despawn() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Selected>();
    let entity = app.world_mut().spawn_empty().id();
    let params = json!({"event":Selected::type_path(), "entity":entity});
    let method = brp::BRP_OBSERVE_METHOD;
    assert_eq!(call(&mut app, method, params.clone())?, Ok(Value::Null));
    app.world_mut().flush();
    app.world_mut().trigger(Selected { entity, index: 42 });
    app.world_mut().despawn(entity);
    let events = call(&mut app, method, params)?.map_err(|error| error.message)?;
    assert_eq!(events[0]["index"], 42);
    Ok(())
}

#[test]
fn component_deserialization_errors_precede_construction_errors() -> Result<(), String> {
    let mut app = app();
    let entity = app.world_mut().spawn_empty().id();
    for (key, value) in [("unknown", json!({})), (u32::type_path(), json!(false))] {
        let components = json!({(Position::type_path()):{}, (key):value});
        let spawn = json!({"components":components});
        let expected =
            brp::process_remote_spawn_entity_request(In(Some(spawn.clone())), app.world_mut());
        assert!(expected.is_err());
        assert_eq!(
            call(&mut app, brp::BRP_SPAWN_ENTITY_METHOD, spawn)?,
            expected
        );
        let insert = json!({"entity":entity,"components":components});
        let expected = brp::process_remote_insert_components_request(
            In(Some(insert.clone())),
            app.world_mut(),
        );
        assert!(expected.is_err());
        assert_eq!(
            call(&mut app, brp::BRP_INSERT_COMPONENTS_METHOD, insert)?,
            expected
        );
    }
    Ok(())
}

#[derive(Reflect)]
struct ModeRow {
    modes: Vec<Mode>,
}

#[derive(Resource, Reflect)]
#[reflect(Resource)]
struct Switches {
    modes: Vec<Mode>,
    rows:  Vec<ModeRow>,
}

#[test]
fn the_first_variant_error_stops_component_and_resource_mutation() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Switches>().insert_resource(Switches {
        modes: vec![Mode::Off],
        rows:  vec![ModeRow {
            modes: vec![Mode::Off],
        }],
    });
    let entity = app
        .world()
        .resource_entity::<Switches>()
        .ok_or("Missing switches")?;
    let name = Switches::type_path();
    for (path, value) in [
        ("modes", json!([{"On":{}},{"On":{}}])),
        ("rows", json!([{"modes":[{"On":{}}]},{}])),
    ] {
        let component = json!({"component":name,"entity":entity,"path":path,"value":value});
        let expected = brp::process_remote_mutate_components_request(
            In(Some(component.clone())),
            app.world_mut(),
        );
        assert!(
            matches!(&expected, Err(error) if error.code == COMPONENT_ERROR && error.message.contains("level")),
            "{expected:?}"
        );
        assert_eq!(
            call(&mut app, brp::BRP_MUTATE_COMPONENTS_METHOD, component)?,
            expected
        );

        let resource = json!({"resource":name,"path":path,"value":value});
        let expected = brp::process_remote_mutate_resources_request(
            In(Some(resource.clone())),
            app.world_mut(),
        );
        assert!(
            matches!(&expected, Err(error) if error.code == RESOURCE_ERROR && error.message.contains("level")),
            "{expected:?}"
        );
        assert_eq!(
            call(&mut app, brp::BRP_MUTATE_RESOURCE_METHOD, resource)?,
            expected
        );
    }
    Ok(())
}

#[test]
fn a_valid_variant_switch_still_checks_later_insertions() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Switches>().insert_resource(Switches {
        modes: vec![Mode::Off],
        rows:  Vec::new(),
    });
    let method = brp::BRP_MUTATE_RESOURCE_METHOD;
    let request =
        |value: Value| json!({"resource":Switches::type_path(),"path":"modes","value":value});
    for first in [json!({"On":{"level":4}}), json!({"Automatic":{}})] {
        let params = request(json!([first, {"On":{}}]));
        assert_incomplete(call(&mut app, method, params)?, Mode::type_path());
        assert!(matches!(
            app.world().resource::<Switches>().modes.as_slice(),
            [Mode::Off]
        ));
    }
    assert_eq!(
        call(&mut app, method, request(json!([{"Automatic":{}}])))?,
        Ok(Value::Null)
    );
    assert!(matches!(
        app.world().resource::<Switches>().modes.as_slice(),
        [Mode::Automatic { level: 0 }]
    ));
    Ok(())
}

#[derive(Resource, Reflect)]
#[reflect(Resource)]
struct Positions {
    points: Vec<Position>,
}

#[test]
fn mutations_require_complete_new_list_elements() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Positions>()
        .insert_resource(Positions { points: vec![] });
    let name = Positions::type_path();
    let entity = app
        .world()
        .resource_entity::<Positions>()
        .ok_or("Missing Positions resource entity")?;
    for (method, mut request) in [
        (
            brp::BRP_MUTATE_COMPONENTS_METHOD,
            json!({"component":name,"entity":entity}),
        ),
        (brp::BRP_MUTATE_RESOURCE_METHOD, json!({"resource":name})),
    ] {
        app.world_mut().resource_mut::<Positions>().points.clear();
        request["path"] = json!("points");
        request["value"] = json!([{}]);
        assert_incomplete(
            call(&mut app, method, request.clone())?,
            Position::type_path(),
        );
        request["value"] = json!([{"x":3}]);
        assert_eq!(call(&mut app, method, request.clone())?, Ok(Value::Null));
        request["value"] = json!([{}, {}]);
        assert_incomplete(
            call(&mut app, method, request.clone())?,
            Position::type_path(),
        );
        request["value"] = json!([{}]);
        assert_eq!(call(&mut app, method, request)?, Ok(Value::Null));
        assert!(matches!(
            app.world().resource::<Positions>().points.as_slice(),
            [Position { x: 3 }]
        ));
    }
    Ok(())
}

#[derive(Resource, Default)]
struct Sequence(u32);

#[derive(Event, Reflect)]
#[reflect(Event, FromWorld)]
struct Allocated {
    number: u32,
}

impl FromWorld for Allocated {
    fn from_world(world: &mut World) -> Self {
        let mut sequence = world.resource_mut::<Sequence>();
        sequence.0 += 1;
        Self { number: sequence.0 }
    }
}

#[test]
fn one_request_allocates_one_event_number() -> Result<(), String> {
    let mut app = app();
    app.init_resource::<Sequence>().register_type::<Allocated>();
    let params = json!({"event": Allocated::type_path()});
    assert_eq!(
        call(&mut app, brp::BRP_TRIGGER_EVENT_METHOD, params)?,
        Ok(Value::Null)
    );
    assert_eq!(app.world().resource::<Sequence>().0, 1);
    Ok(())
}

#[derive(Reflect, Hash, PartialEq, Eq)]
#[reflect(Hash, PartialEq)]
struct Tag {
    index: u32,
}

#[derive(Reflect, Hash, PartialEq, Eq)]
#[reflect(Hash, PartialEq(compare_tags))]
struct DefaultTag {
    #[reflect(default)]
    index: u32,
}

// Simulate a reflected comparison that rejects a value even when it compares with itself.
fn compare_tags(tag: &DefaultTag, other: &dyn PartialReflect) -> bool {
    tag.index != 1 && other.try_downcast_ref::<DefaultTag>() == Some(tag)
}

#[derive(Resource, Reflect, Default)]
#[reflect(Resource)]
struct Groups {
    defaults: HashSet<DefaultTag>,
    pairs:    Vec<(i32, i32)>,
    rows:     Vec<Cow<'static, [u32]>>,
    tags:     HashSet<Tag>,
}

#[test]
fn complete_tuples_and_borrowed_slices_can_extend_lists() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Groups>().init_resource::<Groups>();
    for path in ["pairs", "rows"] {
        let params = json!({"resource":Groups::type_path(), "path":path, "value":[[3,4]]});
        assert_eq!(
            call(&mut app, brp::BRP_MUTATE_RESOURCE_METHOD, params)?,
            Ok(Value::Null)
        );
    }
    let groups = app.world().resource::<Groups>();
    assert_eq!(groups.pairs, [(3, 4)]);
    assert_eq!(groups.rows[0].as_ref(), &[3, 4]);
    Ok(())
}

#[test]
fn set_elements_require_fields_before_hashing() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Groups>().init_resource::<Groups>();
    let method = brp::BRP_MUTATE_RESOURCE_METHOD;
    let mut params = json!({"resource":Groups::type_path(), "path":"tags", "value":[{}]});
    assert_incomplete(call(&mut app, method, params.clone())?, Tag::type_path());
    let insert = json!({"resource":Groups::type_path(), "value":{"tags":[{}]}});
    assert_incomplete(
        call(&mut app, brp::BRP_INSERT_RESOURCE_METHOD, insert)?,
        Tag::type_path(),
    );
    assert!(app.world().resource::<Groups>().tags.is_empty());
    params["value"] = json!([{"index": 7}]);
    assert_eq!(call(&mut app, method, params)?, Ok(Value::Null));
    assert!(
        app.world()
            .resource::<Groups>()
            .tags
            .contains(&Tag { index: 7 })
    );
    Ok(())
}

#[test]
fn set_elements_use_reflected_defaults_and_require_self_equality() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Groups>().init_resource::<Groups>();
    let method = brp::BRP_MUTATE_RESOURCE_METHOD;
    let mut params = json!({"resource":Groups::type_path(), "path":"defaults", "value":[{}]});
    assert_eq!(call(&mut app, method, params.clone())?, Ok(Value::Null));
    params["value"] = json!([{"index":1}]);
    assert_unhashable(call(&mut app, method, params)?, DefaultTag::type_path());
    assert!(
        app.world()
            .resource::<Groups>()
            .defaults
            .contains(&DefaultTag { index: 0 })
    );
    Ok(())
}

#[test]
fn a_later_parse_error_keeps_the_first_set_error_and_the_next_request_runs() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Groups>().init_resource::<Groups>();
    let method = brp::BRP_MUTATE_RESOURCE_METHOD;
    let request = |path: &str, value: Value| json!({"resource":Groups::type_path(), "path":path, "value":value});
    assert_incomplete(
        call(&mut app, method, request("tags", json!([{}, {"indx":7}])))?,
        Tag::type_path(),
    );
    assert_unhashable(
        call(
            &mut app,
            method,
            request("defaults", json!([{"index":1}, {"indx":7}])),
        )?,
        DefaultTag::type_path(),
    );
    app.update();
    assert_eq!(
        call(&mut app, method, request("tags", json!([{"index":7}])))?,
        Ok(Value::Null)
    );
    assert!(
        app.world()
            .resource::<Groups>()
            .tags
            .contains(&Tag { index: 7 })
    );
    Ok(())
}

#[test]
fn bevy_reports_misspelled_set_fields() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Groups>().init_resource::<Groups>();
    let params = json!({"resource":Groups::type_path(), "path":"tags", "value":[{"indx":7}]});
    let expected =
        brp::process_remote_mutate_resources_request(In(Some(params.clone())), app.world_mut());
    assert!(
        matches!(&expected, Err(error) if error.message.contains("unknown field") && error.message.contains("indx")),
        "{expected:?}"
    );
    assert_eq!(
        call(&mut app, brp::BRP_MUTATE_RESOURCE_METHOD, params)?,
        expected
    );
    Ok(())
}

#[test]
fn installing_a_guard_keeps_the_builtin_handler_for_its_alias() -> Result<(), String> {
    let mut app = App::new();
    app.register_type::<FileDragAndDrop>()
        .add_message::<FileDragAndDrop>()
        .add_plugins(bevy_remote::RemotePlugin::default());
    let name = brp::BRP_WRITE_MESSAGE_METHOD;
    let alias = "application.write_message";
    let Some(RemoteMethodSystemId::Instant(original)) =
        app.world().resource::<RemoteMethods>().get(name).copied()
    else {
        return Err("Missing built-in message handler".into());
    };
    app.world_mut()
        .resource_mut::<RemoteMethods>()
        .insert(alias, RemoteMethodSystemId::Instant(original));
    install(app.world_mut());
    let methods = app.world().resource::<RemoteMethods>();
    assert!(
        matches!(methods.get(name), Some(RemoteMethodSystemId::Instant(id)) if *id != original)
    );
    assert!(
        matches!(methods.get(alias), Some(RemoteMethodSystemId::Instant(id)) if *id == original)
    );

    let ty = FileDragAndDrop::type_path();
    assert_incomplete(call(&mut app, name, json!({"message":ty}))?, ty);
    let drop = FileDragAndDrop::DroppedFile {
        window:   app.world_mut().spawn_empty().id(),
        path_buf: "drawing.png".into(),
    };
    assert_eq!(
        call(&mut app, alias, json!({"message":ty, "value":drop}))?,
        Ok(Value::Null)
    );
    let mut messages = app.world_mut().resource_mut::<Messages<FileDragAndDrop>>();
    assert_eq!(messages.drain().collect::<Vec<_>>(), [drop]);
    Ok(())
}

#[test]
fn failed_mutation_does_not_register_a_missing_component() -> Result<(), String> {
    let mut app = app();
    let entity = app.world_mut().spawn_empty().id();
    let params = json!({"component":Position::type_path(), "entity":entity, "path":"x", "value":3});
    assert!(
        app.world()
            .components()
            .component_id::<Position>()
            .is_none()
    );
    let expected =
        brp::process_remote_mutate_components_request(In(Some(params.clone())), app.world_mut());
    assert!(expected.is_err());
    assert_eq!(
        call(&mut app, brp::BRP_MUTATE_COMPONENTS_METHOD, params)?,
        expected
    );
    assert!(
        app.world()
            .components()
            .component_id::<Position>()
            .is_none()
    );
    Ok(())
}

#[derive(Component, Reflect)]
#[reflect(Component)]
#[component(immutable)]
struct FixedPosition {
    x: i32,
}

#[test]
fn a_missing_immutable_component_returns_an_error_and_the_next_mutation_runs() -> Result<(), String>
{
    let mut app = app();
    app.register_type::<FixedPosition>();
    let entity = app.world_mut().spawn(Position { x: 1 }).id();
    let method = brp::BRP_MUTATE_COMPONENTS_METHOD;
    let params = |name: &str| json!({"component":name, "entity":entity, "path":"x", "value":3});
    let name = FixedPosition::type_path();
    assert!(
        app.world()
            .components()
            .component_id::<FixedPosition>()
            .is_none()
    );
    assert_eq!(
        call(&mut app, method, params(name))?,
        Err(BrpError::component_error(format!(
            "Cannot reflect component `{name}`"
        )))
    );
    assert!(
        app.world()
            .components()
            .component_id::<FixedPosition>()
            .is_none()
    );
    assert_eq!(
        call(&mut app, method, params(Position::type_path()))?,
        Ok(Value::Null)
    );
    app.update();
    assert!(matches!(
        app.world().get::<Position>(entity),
        Some(Position { x: 3 })
    ));
    Ok(())
}

#[test]
fn queued_immutable_component_returns_the_missing_component_error() -> Result<(), String> {
    let mut app = app();
    app.register_type::<FixedPosition>();
    let entity = app.world_mut().spawn_empty().id();
    let name = FixedPosition::type_path();
    let params = json!({"component":name, "entity":entity, "path":"x", "value":3});
    let id = app
        .world()
        .components_queue()
        .queue_register_component::<FixedPosition>();
    let components = app.world().components();
    assert_eq!(components.get_id(TypeId::of::<FixedPosition>()), Some(id));
    assert!(components.get_info(id).is_none());
    assert_eq!(
        call(&mut app, brp::BRP_MUTATE_COMPONENTS_METHOD, params)?,
        Err(BrpError::component_error(format!(
            "Cannot reflect component `{name}`"
        )))
    );
    app.update();
    assert!(app.world().get_entity(entity).is_ok());
    Ok(())
}

#[derive(Component)]
struct NestedPosition(FixedPosition);

#[test]
fn custom_read_preserves_queued_component_immutability() -> Result<(), String> {
    let mut app = app();
    app.register_type::<FixedPosition>();
    let access = ReflectComponent::new(ReflectComponentFns {
        reflect: |entity| {
            entity
                .get::<NestedPosition>()
                .map(|nested| &nested.0 as &dyn Reflect)
        },
        ..ReflectComponentFns::new::<FixedPosition>()
    });
    let ty = TypeId::of::<FixedPosition>();
    app.world()
        .resource::<AppTypeRegistry>()
        .write()
        .get_mut(ty)
        .ok_or("Missing FixedPosition registration")?
        .insert(access.clone());
    let entity = app
        .world_mut()
        .spawn((NestedPosition(FixedPosition { x: 1 }), Position { x: 2 }))
        .id();
    let id = app
        .world()
        .components_queue()
        .queue_register_component::<FixedPosition>();
    let components = app.world().components();
    assert_eq!(components.get_id(ty), Some(id));
    assert!(components.get_info(id).is_none());
    assert!(
        components
            .get_descriptor(id)
            .is_some_and(|descriptor| !descriptor.mutable())
    );
    assert!(access.reflect(app.world().entity(entity)).is_some());

    let method = brp::BRP_MUTATE_COMPONENTS_METHOD;
    let params = |name: &str| json!({"component":name, "entity":entity, "path":"x", "value":3});
    let name = FixedPosition::type_path();
    assert_eq!(
        call(&mut app, method, params(name))?,
        Err(brp_request::invalid_params(format!("{name} is immutable")))
    );
    assert_eq!(
        call(&mut app, method, params(Position::type_path()))?,
        Ok(Value::Null)
    );
    app.update();
    assert!(matches!(
        app.world().get::<Position>(entity),
        Some(Position { x: 3 })
    ));
    Ok(())
}

#[derive(Component)]
struct NestedGroups(Groups);

#[test]
fn custom_component_access_checks_set_elements_before_mutation() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Groups>();
    let access = ReflectComponentFns {
        reflect: |entity| {
            entity
                .get::<NestedGroups>()
                .map(|groups| &groups.0 as &dyn Reflect)
        },
        reflect_mut: |entity| {
            entity
                .into_mut::<NestedGroups>()
                .map(|groups| groups.map_unchanged(|nested| &mut nested.0 as &mut dyn Reflect))
        },
        ..ReflectComponentFns::new::<Groups>()
    };
    app.world()
        .resource::<AppTypeRegistry>()
        .write()
        .get_mut(TypeId::of::<Groups>())
        .ok_or("Missing Groups registration")?
        .insert(ReflectComponent::new(access));
    let entity = app.world_mut().spawn(NestedGroups(Groups::default())).id();
    let method = brp::BRP_MUTATE_COMPONENTS_METHOD;
    let mut params =
        json!({"component":Groups::type_path(), "entity":entity, "path":"tags", "value":[{}]});
    assert!(
        app.world()
            .components()
            .get_id(TypeId::of::<Groups>())
            .is_none()
    );
    assert_incomplete(call(&mut app, method, params.clone())?, Tag::type_path());
    assert!(
        app.world()
            .get::<NestedGroups>(entity)
            .ok_or("Missing groups")?
            .0
            .tags
            .is_empty()
    );
    params["value"] = json!([{"index": 7}]);
    assert_eq!(call(&mut app, method, params)?, Ok(Value::Null));
    let groups = app
        .world()
        .get::<NestedGroups>(entity)
        .ok_or("Missing groups")?;
    assert!(groups.0.tags.contains(&Tag { index: 7 }));
    Ok(())
}

#[derive(Event, Reflect)]
#[reflect(Event)]
struct Pairs {
    values: HashSet<(i32, i32)>,
}

#[test]
fn a_registered_set_deserializer_accepts_tuples() -> Result<(), String> {
    let mut app = app();
    app.register_type::<Pairs>()
        .register_type_data::<HashSet<(i32, i32)>, ReflectDeserialize>();
    let params = json!({"event":Pairs::type_path(),"value":{"values":[[2,3],[4,5]]}});
    assert_eq!(
        call(&mut app, brp::BRP_TRIGGER_EVENT_METHOD, params)?,
        Ok(Value::Null)
    );
    Ok(())
}

mod map_conversion {
    use std::any::Any;
    use std::collections::BTreeMap;
    use std::sync::LazyLock;

    use bevy::reflect::ApplyError;
    use bevy::reflect::GetTypeRegistration;
    use bevy::reflect::OpaqueInfo;
    use bevy::reflect::ReflectMut;
    use bevy::reflect::ReflectOwned;
    use bevy::reflect::TypeInfo;
    use bevy::reflect::Typed;
    use serde::Deserialize;

    use super::*;

    // This key supports FromReflect but uses the default fallible opaque conversion.
    #[derive(Clone, Copy, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, TypePath)]
    struct Key(u32);

    impl Typed for Key {
        fn type_info() -> &'static TypeInfo {
            static INFO: LazyLock<TypeInfo> =
                LazyLock::new(|| TypeInfo::Opaque(OpaqueInfo::new::<Key>()));
            &INFO
        }
    }

    impl GetTypeRegistration for Key {
        fn get_type_registration() -> TypeRegistration {
            let mut registration = TypeRegistration::of::<Self>();
            registration.register_type_data::<ReflectDeserialize, Self>();
            registration
        }
    }

    impl FromReflect for Key {
        fn from_reflect(value: &dyn PartialReflect) -> Option<Self> {
            value.try_downcast_ref::<Self>().copied()
        }
    }

    impl PartialReflect for Key {
        fn reflect_partial_eq(&self, other: &dyn PartialReflect) -> Option<bool> {
            let other = other.try_downcast_ref::<Self>()?;
            Some(self == other)
        }
        fn reflect_hash(&self) -> Option<u64> { Some(u64::from(self.0)) }
        fn get_represented_type_info(&self) -> Option<&'static TypeInfo> { Some(Self::type_info()) }
        fn into_partial_reflect(self: Box<Self>) -> Box<dyn PartialReflect> { self }
        fn as_partial_reflect(&self) -> &dyn PartialReflect { self }
        fn as_partial_reflect_mut(&mut self) -> &mut dyn PartialReflect { self }
        fn try_into_reflect(self: Box<Self>) -> Result<Box<dyn Reflect>, Box<dyn PartialReflect>> {
            Ok(self)
        }
        fn try_as_reflect(&self) -> Option<&dyn Reflect> { Some(self) }
        fn try_as_reflect_mut(&mut self) -> Option<&mut dyn Reflect> { Some(self) }
        fn reflect_ref(&self) -> ReflectRef<'_> { ReflectRef::Opaque(self) }
        fn reflect_mut(&mut self) -> ReflectMut<'_> { ReflectMut::Opaque(self) }
        fn reflect_owned(self: Box<Self>) -> ReflectOwned { ReflectOwned::Opaque(self) }
        fn try_apply(&mut self, value: &dyn PartialReflect) -> Result<(), ApplyError> {
            *self = Self::from_reflect(value).ok_or_else(|| ApplyError::MismatchedTypes {
                from_type: value.reflect_type_path().into(),
                to_type:   Self::type_path().into(),
            })?;
            Ok(())
        }
    }

    impl Reflect for Key {
        fn into_any(self: Box<Self>) -> Box<dyn Any> { self }
        fn as_any(&self) -> &dyn Any { self }
        fn as_any_mut(&mut self) -> &mut dyn Any { self }
        fn into_reflect(self: Box<Self>) -> Box<dyn Reflect> { self }
        fn as_reflect(&self) -> &dyn Reflect { self }
        fn as_reflect_mut(&mut self) -> &mut dyn Reflect { self }
        fn set(&mut self, value: Box<dyn Reflect>) -> Result<(), Box<dyn Reflect>> {
            *self = value.take::<Self>()?;
            Ok(())
        }
    }

    #[derive(Reflect)]
    struct Row {
        entries: BTreeMap<Key, u32>,
    }

    #[derive(Reflect, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
    #[reflect(Hash, PartialEq, Deserialize)]
    struct Id(u32);

    #[derive(Reflect)]
    struct OrderedMaps {
        first:  HashMap<Key, u32>,
        second: BTreeMap<Key, u32>,
        third:  BTreeMap<Id, u32>,
    }

    #[derive(Resource, Reflect, Default)]
    #[reflect(Resource)]
    struct Maps {
        ordered: Vec<OrderedMaps>,
        rows:    Vec<Row>,
        ids:     Vec<BTreeMap<Id, u32>>,
        numbers: Vec<BTreeMap<u32, u32>>,
        hashed:  Vec<HashMap<Id, u32>>,
    }

    fn fixture() -> App {
        let mut app = app();
        app.register_type::<Maps>()
            .register_type_data::<HashMap<Key, u32>, ReflectDeserialize>()
            .register_type_data::<BTreeMap<Key, u32>, ReflectDeserialize>()
            .register_type_data::<BTreeMap<Id, u32>, ReflectDeserialize>()
            .register_type_data::<HashMap<Id, u32>, ReflectDeserialize>()
            .init_resource::<Maps>();
        app
    }

    fn request(path: &str, value: Value) -> Value {
        json!({"resource":Maps::type_path(),"path":path,"value":value})
    }

    #[test]
    fn key_conversion_error_precedes_an_incomplete_row() -> Result<(), String> {
        let mut app = fixture();
        let params = request("rows", json!([{"entries":{"5":1}},{}]));
        let expected =
            brp::process_remote_mutate_resources_request(In(Some(params.clone())), app.world_mut());
        assert!(
            matches!(&expected, Err(error) if error.code == RESOURCE_ERROR && error.message.contains("Key")),
            "{expected:?}"
        );
        assert_eq!(
            call(&mut app, brp::BRP_MUTATE_RESOURCE_METHOD, params)?,
            expected
        );
        Ok(())
    }

    #[test]
    fn a_dynamic_tuple_struct_key_cannot_enter_a_map() -> Result<(), String> {
        let mut app = fixture();
        let params = request("ids", json!([{"5":1}]));
        assert_unhashable(
            call(&mut app, brp::BRP_MUTATE_RESOURCE_METHOD, params)?,
            Id::type_path(),
        );
        assert!(app.world().resource::<Maps>().ids.is_empty());
        Ok(())
    }

    #[test]
    fn numeric_tree_keys_and_concrete_hash_keys_convert() -> Result<(), String> {
        let mut app = fixture();
        for path in ["numbers", "hashed"] {
            let params = request(path, json!([{"5":1}]));
            assert_eq!(
                call(&mut app, brp::BRP_MUTATE_RESOURCE_METHOD, params)?,
                Ok(Value::Null)
            );
        }
        let maps = app.world().resource::<Maps>();
        assert_eq!(maps.numbers[0].get(&5), Some(&1));
        assert_eq!(maps.hashed[0].get(&Id(5)), Some(&1));
        Ok(())
    }

    #[test]
    fn an_unregistered_key_constructor_does_not_hide_a_later_unhashable_key() -> Result<(), String>
    {
        let mut app = fixture();
        let method = brp::BRP_MUTATE_RESOURCE_METHOD;
        let params = request(
            "ordered",
            json!([{"first":{"1":2},"second":{},"third":{"3":4}}]),
        );
        assert_unhashable(call(&mut app, method, params)?, Id::type_path());
        assert!(app.world().resource::<Maps>().ordered.is_empty());
        let valid = request("ordered", json!([{"first":{"1":2},"second":{},"third":{}}]));
        assert_eq!(call(&mut app, method, valid)?, Ok(Value::Null));
        assert_eq!(
            app.world().resource::<Maps>().ordered[0].first.get(&Key(1)),
            Some(&2)
        );
        Ok(())
    }

    #[test]
    fn an_unregistered_key_constructor_preserves_a_later_bevy_error() -> Result<(), String> {
        let mut app = fixture();
        let params = request(
            "ordered",
            json!([{"first":{"1":2},"second":{"3":4},"third":{}},{}]),
        );
        let expected =
            brp::process_remote_mutate_resources_request(In(Some(params.clone())), app.world_mut());
        assert!(
            matches!(&expected, Err(error) if error.code == RESOURCE_ERROR && error.message.contains("Key")),
            "{expected:?}"
        );
        assert_eq!(
            call(&mut app, brp::BRP_MUTATE_RESOURCE_METHOD, params)?,
            expected
        );
        Ok(())
    }

    #[derive(Reflect)]
    enum Group {
        Entries(Vec<BTreeMap<Id, u32>>),
    }

    #[derive(Event, Reflect)]
    #[reflect(Event, FromWorld, from_reflect = false)]
    struct LoadMaps {
        ids:     Vec<BTreeMap<Id, u32>>,
        group:   Group,
        rows:    Vec<Row>,
        numbers: Vec<BTreeMap<u32, u32>>,
    }

    impl FromWorld for LoadMaps {
        fn from_world(_: &mut World) -> Self {
            Self {
                ids:     Vec::new(),
                group:   Group::Entries(Vec::new()),
                rows:    Vec::new(),
                numbers: Vec::new(),
            }
        }
    }

    fn load(app: &mut App, value: Value) -> Result<BrpResult, String> {
        let params = json!({"event":LoadMaps::type_path(),"value":value});
        call(app, brp::BRP_TRIGGER_EVENT_METHOD, params)
    }

    #[test]
    fn world_construction_rejects_a_key_that_loses_its_hash() -> Result<(), String> {
        let mut app = fixture();
        app.register_type::<LoadMaps>();
        assert_unhashable(load(&mut app, json!({"ids":[{"5":1}]}))?, Id::type_path());
        Ok(())
    }

    #[test]
    fn world_construction_checks_lists_inside_enum_fields() -> Result<(), String> {
        let mut app = fixture();
        app.register_type::<LoadMaps>();
        assert_unhashable(
            load(&mut app, json!({"group":{"Entries":[{"5":1}]}}))?,
            Id::type_path(),
        );
        Ok(())
    }

    #[test]
    fn world_construction_accepts_valid_collections_after_a_conversion_error() -> Result<(), String>
    {
        let mut app = fixture();
        app.register_type::<LoadMaps>().init_resource::<Sequence>();
        app.add_observer(|event: On<LoadMaps>, mut received: ResMut<Sequence>| {
            if let Some(number) = event.numbers.first().and_then(|map| map.get(&5)) {
                received.0 += *number;
            }
        });
        assert_incomplete(
            load(&mut app, json!({"rows":[{"entries":{"5":1}}]}))?,
            LoadMaps::type_path(),
        );
        assert_eq!(
            load(&mut app, json!({"numbers":[{"5":7}]}))?,
            Ok(Value::Null)
        );
        assert_eq!(app.world().resource::<Sequence>().0, 7);
        Ok(())
    }
}
