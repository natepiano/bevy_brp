//! Exercise the methods that the extras plugin installs without starting an HTTP server.

use std::any::TypeId;
use std::borrow::Cow;

use bevy::diagnostic::FrameCountPlugin;
use bevy::ecs::reflect::ReflectComponentFns;
use bevy::input::InputPlugin;
use bevy::time::TimePlugin;
use bevy::window::ExitCondition;
use bevy::window::FileDragAndDrop;
use bevy::window::WindowPlugin;
use bevy_remote::RemoteMethods;
use bevy_remote::error_codes::ENTITY_NOT_FOUND;
use bevy_remote::error_codes::INVALID_PARAMS;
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
    super::super::build_shared(&mut app);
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
fn render_world_rejects_incomplete_file_drops() -> Result<(), String> {
    use bevy::app::SubApp;
    use bevy::render::RenderApp;
    use bevy::render::RenderScheduleOrder;

    let mut app = App::new();
    let mut render = SubApp::new();
    render.init_resource::<RenderScheduleOrder>();
    render.init_resource::<AppTypeRegistry>();
    render.register_type::<FileDragAndDrop>();
    app.insert_sub_app(RenderApp, render);
    super::super::build_shared(&mut app);
    let world = app.sub_app_mut(RenderApp).world_mut();
    let Some(RemoteMethodSystemId::Instant(id)) = world
        .resource::<RemoteMethods>()
        .get(brp::BRP_WRITE_MESSAGE_METHOD)
        .copied()
    else {
        return Err("Missing render message handler".into());
    };
    let name = FileDragAndDrop::type_path();
    let result = world
        .run_system_with(id, Some(json!({"message":name})))
        .map_err(|error| error.to_string())?;
    assert_incomplete(result, name);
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
    super::super::build_shared(&mut app);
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
    assert_incomplete(call(&mut app, method, params)?, DefaultTag::type_path());
    assert!(
        app.world()
            .resource::<Groups>()
            .defaults
            .contains(&DefaultTag { index: 0 })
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
    super::super::build_shared(&mut app);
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

mod comparison {
    use std::any::Any;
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

    // The derive macro always returns Some for custom equality. This type also needs None.
    #[derive(Clone, Copy, Deserialize, Eq, Hash, PartialEq, TypePath)]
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
            if self.0 == 2 && other.0 == 1 {
                None
            } else {
                Some(self == other)
            }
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

    #[derive(Event, Reflect)]
    #[reflect(Event)]
    struct Keys {
        values: HashSet<Key>,
    }

    #[test]
    fn an_incomparable_incoming_element_returns_an_error_and_the_next_request_runs()
    -> Result<(), String> {
        let mut app = app();
        app.register_type::<Keys>();
        let method = brp::BRP_TRIGGER_EVENT_METHOD;
        let request =
            |values: [u32; 2]| json!({"event": Keys::type_path(), "value":{"values":values}});
        assert_incomplete(call(&mut app, method, request([1, 2]))?, Key::type_path());
        app.update();
        assert_eq!(call(&mut app, method, request([2, 1]))?, Ok(Value::Null));
        Ok(())
    }
}
