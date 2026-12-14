# Builds the Rust workspace (Cargo.toml at the repo root) into one static
# library, libengine_rs.a, and exposes it as the imported target `engine_rs`.
#
# Engine links engine_rs in place of the C modules that have moved to Rust.
# Each moved module keeps its original C sources in the tree as the reference
# implementation for its parity test (tests/parity/), compiled with renamed
# symbols so it can sit in the same binary as the Rust exports.

find_program(CARGO_EXECUTABLE cargo HINTS "$ENV{HOME}/.cargo/bin" REQUIRED)
find_package(Threads REQUIRED)

set(ENGINE_RS_TARGET_DIR "${CMAKE_BINARY_DIR}/cargo")
set(ENGINE_RS_LIB
    "${ENGINE_RS_TARGET_DIR}/release/${CMAKE_STATIC_LIBRARY_PREFIX}engine_rs${CMAKE_STATIC_LIBRARY_SUFFIX}")

file(GLOB_RECURSE ENGINE_RS_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_SOURCE_DIR}/rust/*.rs"
    "${CMAKE_SOURCE_DIR}/rust/*/Cargo.toml")

add_custom_command(
    OUTPUT "${ENGINE_RS_LIB}"
    COMMAND "${CARGO_EXECUTABLE}" build --release --locked -p engine_ffi
            --manifest-path "${CMAKE_SOURCE_DIR}/Cargo.toml"
            --target-dir "${ENGINE_RS_TARGET_DIR}"
    DEPENDS ${ENGINE_RS_SOURCES} "${CMAKE_SOURCE_DIR}/Cargo.toml" "${CMAKE_SOURCE_DIR}/Cargo.lock"
    COMMENT "cargo build -p engine_ffi (libengine_rs)"
    USES_TERMINAL
    VERBATIM)
add_custom_target(engine_rs_cargo DEPENDS "${ENGINE_RS_LIB}")

add_library(engine_rs STATIC IMPORTED GLOBAL)
set_target_properties(engine_rs PROPERTIES IMPORTED_LOCATION "${ENGINE_RS_LIB}")
add_dependencies(engine_rs engine_rs_cargo)

# System libraries Rust's std needs in a static library
# (`rustc --print native-static-libs`).
if(APPLE)
    target_link_libraries(engine_rs INTERFACE "-liconv" "-lSystem" "-lc" "-lm")
elseif(UNIX)
    target_link_libraries(engine_rs INTERFACE gcc_s util rt Threads::Threads m dl c)
endif()

# Every C function that moved to Rust, by module. The parity test builds the
# original C for each module with `-D<name>=c_ref_<name>` for every name here.
set(ENGINE_RS_MATH_SYMBOLS
    # mat4_core.c
    mat4_mul mat4_transpose mat4_inverse mat4_mul_vec4 mat4_mul_vec3
    mat4_determinant mat4_is_equal mat4_lerp mat4_has_nan mat4_has_inf
    # mat4_transform.c
    mat4_translate mat4_scale mat4_rotate mat4_rotate_x mat4_rotate_y mat4_rotate_z
    # mat4_projection.c
    mat4_ortho mat4_look_at mat4_perspective
    # vec3_geometry.c
    vec3_angle_between vec3_slerp vec3_reflect vec3_project vec3_project_plane
    vec3_is_equal vec3_face_forward vec3_orthogonal
    # quat_core.c
    quat_from_axis_angle quat_from_euler quat_to_euler quat_mul quat_rotate_vec3
    quat_to_mat4 quat_slerp quat_normalize quat_conjugate quat_inverse quat_nlerp
    quat_look_rotation)

set(ENGINE_RS_MATH_C_REFERENCE_SOURCES
    src/engine/math/linear_algebra/matrices/mat4/mat4_core.c
    src/engine/math/linear_algebra/matrices/mat4/mat4_transform.c
    src/engine/math/linear_algebra/matrices/mat4/mat4_projection.c
    src/engine/math/linear_algebra/vectors/vec3/vec3_geometry.c
    src/engine/math/linear_algebra/quaternions/quat/quat_core.c)

# Every name src/engine/ecs/ecs.c exports, now provided by rust/engine_ecs.
set(ENGINE_RS_ECS_SYMBOLS
    g_ecs_world
    ecs_world_init ecs_world_free ecs_world_create ecs_world_destroy
    ecs_world_create_default_config
    ecs_create_entity ecs_destroy_entity ecs_get_entity_by_id
    ecs_get_max_entity_id ecs_is_valid ecs_entity_exists
    ecs_add_component ecs_get_component ecs_remove_component ecs_has_component
    ecs_set_component
    ecs_register_component ecs_register_component_simple ecs_get_component_id
    ecs_get_component_info ecs_world_get_stats
    ecs_query_create ecs_query_destroy ecs_query_reset ecs_query_next
    ecs_system_create ecs_world_update ecs_system_destroy
    ecs_system_set_priority ecs_system_set_enabled
    ecs_world_save ecs_world_load)

set(ENGINE_RS_ECS_C_REFERENCE_SOURCES src/engine/ecs/ecs.c)

# src/engine/ecs/mass_system.c, now provided by rust/engine_ecs_mass_system.
set(ENGINE_RS_ECS_MASS_SYSTEM_SYMBOLS
    mass_system_init mass_system_shutdown mass_entity_spawn
    mass_entity_set_target mass_entity_get_transform mass_system_update)

set(ENGINE_RS_ECS_MASS_SYSTEM_C_REFERENCE_SOURCES
    src/engine/ecs/mass_system.c)

# src/engine/ecs/mass_ecb.c: the mass command buffer is now provided by
# rust/engine_ecs (mass_ecb.rs).
set(ENGINE_RS_ECS_MASS_ECB_SYMBOLS
    mass_ecb_create mass_ecb_destroy mass_ecb_create_entity
    mass_ecb_destroy_entity mass_ecb_add_component mass_ecb_remove_component
    mass_ecb_set_component mass_ecb_playback mass_ecb_clear)

set(ENGINE_RS_ECS_MASS_ECB_C_REFERENCE_SOURCES src/engine/ecs/mass_ecb.c)

# src/engine/network/replication/delta_compression.c, now provided by
# rust/engine_net (delta_compression.rs).
set(ENGINE_RS_NET_DELTA_SYMBOLS
    bitstream_create bitstream_destroy bitstream_write_bits bitstream_read_bits
    bitstream_write_bytes bitstream_read_bytes bitstream_flush
    delta_compressor_create delta_compressor_destroy delta_compressor_set_state
    delta_compressor_get_state delta_compressor_create_snapshot
    delta_compressor_acknowledge_snapshot delta_compressor_generate_delta
    delta_compressor_apply_delta
    delta_quantize_float delta_dequantize_float delta_quantize_vector3
    delta_dequantize_vector3 delta_calculate_checksum delta_compare_states
    delta_print_stats)

set(ENGINE_RS_NET_DELTA_C_REFERENCE_SOURCES
    src/engine/network/replication/delta_compression.c)

# src/engine/network/replication/entity_replication.c, now provided by
# rust/engine_net (entity_replication.rs).
set(ENGINE_RS_NET_REPLICATION_SYMBOLS
    replication_create replication_destroy replication_get_system
    replication_spawn_entity replication_despawn_entity replication_update_entity
    replication_set_entity_priority replication_set_entity_dormant
    replication_set_relevancy_distance replication_set_reference_position
    replication_update replication_get_entities_to_replicate
    replication_get_stats replication_reset_stats
    replication_find_entities_by_owner
    replication_generate_update_packet replication_process_update_packet)

set(ENGINE_RS_NET_REPLICATION_C_REFERENCE_SOURCES
    src/engine/network/replication/entity_replication.c)

# src/engine/network/transport/reliable_channel.c, now provided by
# rust/engine_net_transport (reliable_channel.rs).
set(ENGINE_RS_NET_RELIABLE_SYMBOLS
    reliable_channel_create reliable_channel_destroy
    reliable_channel_send reliable_channel_receive reliable_channel_update
    reliable_channel_send_packet reliable_channel_send_ack
    reliable_channel_process_packet reliable_channel_process_ack
    reliable_channel_process_data_packet
    reliable_channel_retransmit_lost_packets
    reliable_channel_cleanup_old_packets reliable_channel_cleanup_acked_packets
    reliable_channel_get_statistics reliable_channel_reset_statistics
    reliable_channel_is_connected)

set(ENGINE_RS_NET_RELIABLE_C_REFERENCE_SOURCES
    src/engine/network/transport/reliable_channel.c)

# src/engine/network/prediction/net_prediction_impl.c, now provided by
# rust/engine_net_prediction (prediction.rs).
set(ENGINE_RS_NET_PREDICTION_SYMBOLS
    prediction_create prediction_destroy
    prediction_add_frame prediction_add_frame_with_input
    prediction_add_enhanced_frame
    prediction_predict_position prediction_predict_rotation
    prediction_predict_full_state
    prediction_reconcile prediction_reconcile_full_state
    prediction_rollback_and_replay prediction_rollback_and_replay_full_state
    prediction_update_smoothing prediction_get_smoothed_position
    prediction_set_network_quality prediction_get_stats
    prediction_clear_history prediction_clear_old_frames
    prediction_get_frame prediction_get_current_position
    prediction_get_current_velocity prediction_was_mispredicted
    prediction_get_last_acknowledged_frame
    prediction_enable_components prediction_set_component_weight
    prediction_get_entity_state prediction_get_entity_errors
    prediction_get_entity_accuracy prediction_get_frames_to_resimulate)

set(ENGINE_RS_NET_PREDICTION_C_REFERENCE_SOURCES
    src/engine/network/prediction/net_prediction_impl.c)

# src/engine/network/packet.c and src/engine/network/rpc_system.c, now provided
# by rust/engine_net_rpc (packet.rs, rpc.rs).
set(ENGINE_RS_NET_RPC_SYMBOLS
    packet_init_write packet_init_read
    packet_write_u8 packet_write_u16 packet_write_u32 packet_write_u64
    packet_write_i8 packet_write_i16 packet_write_i32 packet_write_float
    packet_write_string packet_write_bytes
    packet_read_u8 packet_read_u16 packet_read_u32 packet_read_u64
    packet_read_i8 packet_read_i16 packet_read_i32 packet_read_float
    packet_read_string packet_read_bytes
    packet_get_header packet_read_fragment_header packet_finalize
    packet_fragment_data packet_reassemble_fragment
    packet_compress packet_decompress
    rpc_register rpc_dispatch rpc_params_init rpc_params_from_data
    rpc_send rpc_broadcast rpc_send_to_client rpc_process_packet rpc_update
    rpc_send_reliable rpc_broadcast_reliable rpc_send_to_client_reliable
    rpc_call rpc_reply rpc_init rpc_shutdown)

set(ENGINE_RS_NET_RPC_C_REFERENCE_SOURCES
    src/engine/network/packet.c
    src/engine/network/rpc_system.c)

# src/engine/network/transport/tcp_socket.c, now provided by
# rust/engine_net_tcp (tcp.rs; unix only, like the engine's network code).
set(ENGINE_RS_NET_TCP_SYMBOLS
    tcp_socket_create tcp_socket_destroy
    tcp_socket_bind tcp_socket_listen tcp_socket_accept
    tcp_socket_connect tcp_socket_disconnect
    tcp_socket_set_blocking tcp_socket_set_timeout
    tcp_socket_send tcp_socket_receive
    tcp_address_from_string tcp_address_to_string
    tcp_address_equals tcp_address_set_port
    tcp_socket_get_stats tcp_socket_reset_stats
    tcp_socket_get_last_error tcp_socket_would_block)

set(ENGINE_RS_NET_TCP_C_REFERENCE_SOURCES
    src/engine/network/transport/tcp_socket.c)

# src/engine/network/protocol/network_protocol.c, now provided by
# rust/engine_net_protocol (protocol.rs).
set(ENGINE_RS_NET_PROTOCOL_SYMBOLS
    protocol_create protocol_destroy protocol_initialize protocol_shutdown
    protocol_update protocol_add_connection protocol_remove_connection
    protocol_get_connection protocol_find_connection_by_address
    protocol_send_packet protocol_broadcast_packet protocol_receive_packet
    protocol_process_packet protocol_register_handler
    protocol_unregister_handler calculate_checksum validate_packet
    serialize_packet_header deserialize_packet_header parse_address
    address_equals address_hash protocol_get_stats protocol_reset_stats
    protocol_send_reliable protocol_send_unreliable)

set(ENGINE_RS_NET_PROTOCOL_C_REFERENCE_SOURCES
    src/engine/network/protocol/network_protocol.c)

# src/engine/network/security/encryption.c, now provided by
# rust/engine_net_encryption (encryption.rs).
set(ENGINE_RS_NET_ENCRYPTION_SYMBOLS
    encryption_init encryption_shutdown
    encryption_encrypt_player_data encryption_decrypt_player_data
    encryption_hash_password encryption_verify_password
    encryption_generate_salt
    encryption_rotate_player_key encryption_rotate_master_key
    encryption_should_rotate_keys encryption_update_key_rotation_interval
    encryption_get_statistics)

set(ENGINE_RS_NET_ENCRYPTION_C_REFERENCE_SOURCES
    src/engine/network/security/encryption.c)

# The anti-cheat in src/engine/network/security/authentication.c, now
# provided by rust/engine_net_anticheat (anticheat.rs).
set(ENGINE_RS_NET_ANTICHEAT_SYMBOLS
    anticheat_init anticheat_shutdown
    anticheat_validate_movement anticheat_validate_combat
    anticheat_validate_client
    anticheat_ban_player anticheat_kick_player anticheat_is_player_banned
    anticheat_get_statistics anticheat_update_settings)

set(ENGINE_RS_NET_ANTICHEAT_C_REFERENCE_SOURCES
    src/engine/network/security/authentication.c)

# src/engine/network/matchmaking/lobby_system.c, now provided by
# rust/engine_net_lobby (lobby.rs). The LobbySystem methods are reached
# through its table, so only the factory and the helpers are symbols.
set(ENGINE_RS_NET_LOBBY_SYMBOLS
    lobby_create_system lobby_destroy_system
    lobby_type_to_string game_mode_to_string
    lobby_state_to_string player_state_to_string
    lobby_validate_name lobby_validate_password lobby_is_compatible_version)

set(ENGINE_RS_NET_LOBBY_C_REFERENCE_SOURCES
    src/engine/network/matchmaking/lobby_system.c)

# src/engine/network/replication/net_replication.c, now provided by
# rust/engine_net_replication (replication.rs).
set(ENGINE_RS_NET_PROPERTY_REPLICATION_SYMBOLS
    net_replication_create net_replication_destroy
    net_register_object net_add_property net_add_string_property
    net_register_rpc net_update_relevancy net_set_priority
    net_replicate_objects)

set(ENGINE_RS_NET_PROPERTY_REPLICATION_C_REFERENCE_SOURCES
    src/engine/network/replication/net_replication.c)

# src/engine/network/content_sharing_system.c, now provided by
# rust/engine_net_content (content.rs).
set(ENGINE_RS_NET_CONTENT_SYMBOLS
    content_sharing_init content_sharing_shutdown
    content_sharing_login content_sharing_logout content_sharing_update
    content_sharing_create_package content_sharing_upload_content
    content_sharing_download_content content_sharing_search
    content_sharing_rate_content content_sharing_post_comment
    content_sharing_set_callbacks content_sharing_enable_auto_sync
    content_sharing_sync_content content_sharing_validate_package
    content_sharing_get_content_statistics)

set(ENGINE_RS_NET_CONTENT_C_REFERENCE_SOURCES
    src/engine/network/content_sharing_system.c)

# src/engine/network/socket.c (UDP), now provided by rust/engine_net_socket
# (socket.rs).
set(ENGINE_RS_NET_SOCKET_SYMBOLS
    socket_create socket_create_typed socket_close
    socket_send socket_receive socket_get_error socket_get_stats)

set(ENGINE_RS_NET_SOCKET_C_REFERENCE_SOURCES
    src/engine/network/socket.c)

# src/engine/network/transport/udp_socket.c, now provided by
# rust/engine_net_udp (udp.rs).
set(ENGINE_RS_NET_UDP_SYMBOLS
    network_initialize network_shutdown network_is_initialized
    udp_socket_create udp_socket_destroy udp_socket_bind udp_socket_connect
    udp_socket_disconnect udp_socket_set_blocking udp_socket_set_timeout
    udp_socket_send udp_socket_send_to udp_socket_receive
    udp_socket_receive_from udp_address_from_string udp_address_to_string
    udp_address_equals udp_address_set_port udp_socket_get_stats
    udp_socket_reset_stats udp_socket_get_last_error udp_socket_would_block)

set(ENGINE_RS_NET_UDP_C_REFERENCE_SOURCES
    src/engine/network/transport/udp_socket.c)

set(ENGINE_RS_NET_CONNECTION_SYMBOLS
    connection_manager_create connection_manager_destroy
    connection_manager_connect connection_manager_disconnect
    connection_manager_get_state connection_manager_get_info
    connection_manager_set_bandwidth_limit connection_manager_send_packet
    connection_manager_receive_packets connection_manager_free_packet
    connection_manager_free_packets
    connection_manager_set_state_change_callback
    connection_manager_set_packet_received_callback
    connection_manager_set_disconnection_callback connection_manager_update
    connection_manager_get_statistics connection_manager_create_server
    connection_manager_shutdown_server connection_manager_is_server)

set(ENGINE_RS_NET_CONNECTION_C_REFERENCE_SOURCES
    src/engine/network/connection_manager.c)

set(ENGINE_RS_NET_STATE_SYNC_SYMBOLS
    state_sync_create state_sync_destroy state_sync_register_entity
    state_sync_unregister_entity state_sync_update_position
    state_sync_update_rotation state_sync_update_velocity
    state_sync_update_animation state_sync_update_property
    state_sync_create_snapshot state_sync_free_snapshot state_sync_apply_state
    state_sync_apply_snapshot state_sync_get_interpolated_state
    state_sync_delta_compress_snapshot state_sync_free_delta_compressed
    state_sync_delta_decompress state_sync_predict_state
    state_sync_get_statistics state_sync_set_update_rate
    state_sync_set_interpolation_enabled state_sync_set_prediction_enabled)

set(ENGINE_RS_NET_STATE_SYNC_C_REFERENCE_SOURCES
    src/engine/network/state_sync.c)

# src/engine/network/network_replication.c (per-client delta snapshots), now
# provided by rust/engine_net_snapshots (replication.rs).
set(ENGINE_RS_NET_SNAPSHOTS_SYMBOLS
    network_replication_init network_replication_shutdown
    network_replication_server_update network_replication_client_update
    network_replication_update network_replication_set_relevancy_distance
    network_replication_set_entity_position network_replication_set_owner
    network_replication_get_owner network_replication_process_ack
    network_replication_process_snapshot network_replication_process_destroy
    network_replication_add_entity network_replication_remove_entity
    network_replication_update_entity
    network_replication_set_replication_rate
    network_replication_set_compression_enabled
    network_replication_get_entity_count network_replication_is_server
    network_replication_get_last_sequence_number
    network_replication_clear_all_entities
    network_replication_get_statistics)

set(ENGINE_RS_NET_SNAPSHOTS_C_REFERENCE_SOURCES
    src/engine/network/network_replication.c)

# src/engine/network/server_performance_tracker.c, now provided by
# rust/engine_net_perf (tracker.rs).
set(ENGINE_RS_NET_PERF_SYMBOLS
    platform_get_cpu_usage platform_get_memory_usage
    platform_get_network_stats platform_get_process_time
    server_perf_tracker_init server_perf_tracker_shutdown
    server_perf_tracker_start server_perf_tracker_stop
    server_perf_tracker_update server_perf_submit_metrics
    server_perf_collect_cpu_metrics server_perf_collect_memory_metrics
    server_perf_collect_network_metrics server_perf_collect_server_metrics
    server_perf_is_healthy server_perf_get_worst_alert_level
    server_perf_get_active_alert_count server_perf_get_current_metrics
    server_perf_get_metrics_at_time server_perf_get_average_metrics
    server_perf_get_average_cpu_usage server_perf_get_average_memory_usage
    server_perf_get_average_latency server_perf_set_thresholds
    server_perf_get_default_thresholds server_perf_get_alerts
    server_perf_clear_alerts server_perf_set_update_interval
    server_perf_set_callbacks server_perf_print_metrics
    server_perf_print_summary server_perf_export_to_csv)

set(ENGINE_RS_NET_PERF_C_REFERENCE_SOURCES
    src/engine/network/server_performance_tracker.c)

# src/engine/network/network_manager.c (server, client, failover), now
# provided by rust/engine_net_manager (manager.rs). The duplicate
# src/engine/network/multiplayer/network_impl.c is not ported (see
# cmake/sources.cmake).
set(ENGINE_RS_NET_MANAGER_SYMBOLS
    network_server_start network_server_stop network_server_broadcast
    network_server_send_to_client network_server_get_client_count
    network_server_get_clients network_client_connect
    network_client_disconnect network_client_send network_client_is_connected
    network_client_get_id network_client_add_backup network_update
    network_get_error_string network_is_valid_address network_is_valid_port
    network_get_local_ip)

set(ENGINE_RS_NET_MANAGER_C_REFERENCE_SOURCES
    src/engine/network/network_manager.c)

# src/engine/gameplay/combat/status_effects.c, now provided by
# rust/engine_gameplay_status (status.rs).
set(ENGINE_RS_GAMEPLAY_STATUS_SYMBOLS
    status_sys_init status_sys_shutdown status_sys_update
    status_sys_apply_effect status_sys_apply_effect_with_source
    status_sys_remove_effect status_sys_clear_all_effects
    status_sys_has_effect status_sys_get_effect_magnitude
    status_sys_get_effect_remaining_time status_sys_get_effect_stack_count
    status_sys_get_active_effects status_sys_get_statistics
    status_sys_debug_print_entity status_sys_debug_print_all
    status_sys_is_initialized)

set(ENGINE_RS_GAMEPLAY_STATUS_C_REFERENCE_SOURCES
    src/engine/gameplay/combat/status_effects.c)

# src/engine/gameplay/combat/hitbox.c and projectile.c, now provided by
# rust/engine_gameplay_combat (hitbox.rs, projectile.rs).
set(ENGINE_RS_GAMEPLAY_COMBAT_SYMBOLS
    hitbox_system_init hitbox_system_shutdown hitbox_system_update
    hitbox_create_temporary hitbox_create_sphere hitbox_create_box
    hitbox_create_capsule hitbox_activate hitbox_deactivate hitbox_set_active
    hitbox_system_raycast hitbox_system_query_sphere
    hitbox_timer_create timer_update timer_reset timer_set_duration
    timer_get_progress timer_is_expired timer_destroy
    projectile_system_init projectile_system_shutdown projectile_system_update
    projectile_spawn projectile_create projectile_create_arrow
    projectile_create_fireball projectile_create_homing projectile_set_homing
    projectile_set_gravity projectile_set_drag projectile_set_behavior
    projectile_set_penetration projectile_set_explosion projectile_set_light
    projectile_get_active projectile_get_position projectile_get_velocity
    projectile_get_age projectile_get_statistics projectile_debug_render
    projectile_is_initialized)

set(ENGINE_RS_GAMEPLAY_COMBAT_C_REFERENCE_SOURCES
    src/engine/gameplay/combat/hitbox.c
    src/engine/gameplay/combat/projectile.c)

# src/engine/gameplay/combat/health.c, now provided by
# rust/engine_gameplay_health (health.rs).
set(ENGINE_RS_GAMEPLAY_HEALTH_SYMBOLS
    health_system_init health_system_shutdown health_create_component
    health_destroy_component health_apply_damage health_apply_healing
    health_update health_get_percentage health_is_alive
    health_is_at_full_health health_revive)

set(ENGINE_RS_GAMEPLAY_HEALTH_C_REFERENCE_SOURCES
    src/engine/gameplay/combat/health.c)

# src/engine/gameplay/combat/damage_system.c, now provided by
# rust/engine_gameplay_damage (damage.rs).
set(ENGINE_RS_GAMEPLAY_DAMAGE_SYMBOLS
    damage_system_init damage_system_shutdown damage_event_create
    damage_event_emit damage_event_emit_simple damage_system_process_events
    damage_system_clear_events damage_calculate_final damage_type_to_string
    damage_can_crit)

set(ENGINE_RS_GAMEPLAY_DAMAGE_C_REFERENCE_SOURCES
    src/engine/gameplay/combat/damage_system.c)

# src/engine/gameplay/magic/spell_system.c, now provided by
# rust/engine_gameplay_spell (spell.rs).
set(ENGINE_RS_GAMEPLAY_SPELL_SYMBOLS
    spell_system_init spell_system_shutdown spell_system_register_spell
    spell_system_register_combination spell_system_combine spell_system_get_spell
    spell_system_get_element_name)

set(ENGINE_RS_GAMEPLAY_SPELL_C_REFERENCE_SOURCES
    src/engine/gameplay/magic/spell_system.c)

# src/engine/gameplay/inventory/item_db.c, now provided by
# rust/engine_gameplay_item (item.rs). inventory/item.c is in no build.
set(ENGINE_RS_INVENTORY_ITEM_DB_SYMBOLS
    item_database_init item_database_shutdown item_database_register
    item_database_load_from_json item_database_get item_database_get_by_name
    item_database_get_max_stack item_database_get_weight item_database_get_value
    item_database_get_items_by_type item_database_get_items_by_rarity
    item_database_get_count item_database_exists item_create_stack
    item_create_stack_by_name item_stack_clone item_database_register_defaults)

set(ENGINE_RS_INVENTORY_ITEM_DB_C_REFERENCE_SOURCES
    src/engine/gameplay/inventory/item_db.c)

# src/engine/gameplay/crafting_system.c, now provided by
# rust/engine_gameplay_crafting (crafting.rs).
set(ENGINE_RS_CRAFTING_SYMBOLS
    crafting_init crafting_shutdown crafting_add_recipe crafting_add_recipe_ingredient
    crafting_add_recipe_result crafting_add_station crafting_set_station_item
    crafting_find_matching_recipe crafting_start_crafting crafting_update
    crafting_cancel_crafting crafting_get_recipe crafting_get_station
    crafting_get_all_recipes crafting_get_recipes_by_station crafting_discover_recipe
    crafting_station_is_active crafting_recipe_get_name crafting_recipe_get_primary)

set(ENGINE_RS_CRAFTING_C_REFERENCE_SOURCES
    src/engine/gameplay/crafting_system.c)

# src/engine/gameplay/food_system.c, now provided by rust/engine_gameplay_food
# (food.rs). It calls the item database and the crafting table, which are the
# Rust ports on both sides; the driver runs the two sides in separate phases.
set(ENGINE_RS_FOOD_SYSTEM_SYMBOLS
    food_system_init food_system_shutdown food_add_item food_add_nutrient
    food_set_preparation food_set_buff food_consume_item food_cook_item
    food_set_cooking_result food_register_furnace_recipes food_set_cooking_recipe
    food_update_player food_set_activity_level food_set_metabolism food_is_spoiled
    food_get_nutrition_level food_get_nutrition_status food_get_item food_get_all_items)

set(ENGINE_RS_FOOD_SYSTEM_C_REFERENCE_SOURCES
    src/engine/gameplay/food_system.c)

# src/engine/gameplay/food_ui.c, now provided by rust/engine_gameplay_food
# (food_ui.rs). It reads the food table through food_get_item, which is the
# Rust port in both builds of the parity test.
set(ENGINE_RS_FOOD_UI_SYMBOLS
    food_ui_create food_ui_destroy food_ui_show_tooltip food_ui_hide_tooltip)

set(ENGINE_RS_FOOD_UI_C_REFERENCE_SOURCES
    src/engine/gameplay/food_ui.c)

# src/engine/gameplay/combat/player_combat.c, now provided by
# rust/engine_gameplay_player_combat. The ECS it reads is the Rust engine_ecs
# on both sides; combat_create_melee_attack is still C and the driver records it.
set(ENGINE_RS_PLAYER_COMBAT_SYMBOLS
    player_attack_entity)

set(ENGINE_RS_PLAYER_COMBAT_C_REFERENCE_SOURCES
    src/engine/gameplay/combat/player_combat.c)

# src/engine/gameplay/combat_system_impl.c, now provided by
# rust/engine_gameplay_combat_system. The subsystems it calls are Rust on both
# sides; the driver runs the two sides in separate phases.
set(ENGINE_RS_COMBAT_SYSTEM_SYMBOLS
    combat_system_init combat_system_shutdown combat_system_update
    combat_system_update_hitboxes combat_create_melee_attack combat_fire_projectile
    combat_create_ability_attack combat_apply_status_effect combat_create_area_effect
    combat_start_combo combat_advance_combo combat_process_combos
    combat_update_status_effects combat_process_area_effects)

set(ENGINE_RS_COMBAT_SYSTEM_C_REFERENCE_SOURCES
    src/engine/gameplay/combat_system_impl.c)

# src/engine/gameplay/gameplay_abilities.c, now provided by
# rust/engine_gameplay_abilities. It holds no process-wide state.
set(ENGINE_RS_GAMEPLAY_ABILITIES_SYMBOLS
    gas_create_component gas_destroy_component gas_give_ability gas_grant_ability
    gas_apply_effect_to_self gas_try_activate_ability gas_activate_ability
    gas_can_activate gas_cancel_ability gas_get_ability_stats gas_update
    gas_add_attribute gas_set_attribute_value gas_get_attribute_value gas_remove_effect
    gas_has_tag)

set(ENGINE_RS_GAMEPLAY_ABILITIES_C_REFERENCE_SOURCES
    src/engine/gameplay/gameplay_abilities.c)

# src/engine/gameplay/inventory_system.c, now provided by
# rust/engine_gameplay_inventory. It holds no process-wide state.
set(ENGINE_RS_INVENTORY_SYMBOLS
    container_create container_destroy container_init container_cleanup
    container_add_item container_add_item_to_slot container_remove_item
    container_remove_item_by_id container_swap_slots container_transfer
    container_split_stack container_has_item container_count_item container_find_item
    container_find_empty_slot container_find_stackable_slot container_is_full
    container_is_empty container_get_used_slots container_get_weight
    container_sort_by_type container_sort_by_rarity container_sort_by_value
    container_consolidate_stacks container_clear inventory_component_create
    inventory_component_destroy inventory_get_main inventory_get_quickslots
    inventory_add_gold inventory_remove_gold)

set(ENGINE_RS_INVENTORY_C_REFERENCE_SOURCES
    src/engine/gameplay/inventory_system.c)

# src/engine/gameplay/save_system.c, now provided by rust/engine_gameplay_save.
# The slots are process-wide state and both sides write the same files, so the
# parity driver runs the C phase and the Rust phase in turn on cleared state.
set(ENGINE_RS_SAVE_SYMBOLS
    save_init save_shutdown save_get_slot_count save_slot_exists save_get_slot_name
    save_get_slot_timestamp save_game load_game delete_save save_export save_import
    save_get_info save_verify save_cleanup save_set_clock)

set(ENGINE_RS_SAVE_C_REFERENCE_SOURCES
    src/engine/gameplay/save_system.c)

# src/engine/gameplay/dialogue_system.c, now provided by
# rust/engine_gameplay_dialogue. The tree table and the session are
# process-wide, so the parity driver runs the two sides in turn, each from a
# shut-down state.
set(ENGINE_RS_DIALOGUE_SYMBOLS
    dialogue_init dialogue_shutdown dialogue_create_tree dialogue_add_node
    dialogue_add_choice dialogue_add_condition dialogue_start_conversation
    dialogue_end_conversation dialogue_is_active dialogue_get_current_text
    dialogue_get_current_speaker dialogue_get_choice_count dialogue_get_choice_text
    dialogue_select_choice dialogue_advance_to_next dialogue_find_by_npc
    dialogue_find_by_id dialogue_set_start_node dialogue_set_end_node
    dialogue_get_session_info dialogue_export_tree)

set(ENGINE_RS_DIALOGUE_C_REFERENCE_SOURCES
    src/engine/gameplay/dialogue_system.c)

# src/engine/gameplay/replay_system.c, now provided by rust/engine_gameplay_replay.
# The session is process-wide and both sides use the same replay file, so the
# parity driver runs the C phase and the Rust phase in turn on cleared state.
set(ENGINE_RS_REPLAY_SYMBOLS
    replay_init replay_shutdown replay_start_recording replay_stop_recording
    replay_start_playback replay_stop_playback replay_is_recording replay_is_playing
    replay_add_frame replay_add_event replay_add_input_event replay_add_position_event
    replay_add_rotation_event replay_update replay_process_event replay_save replay_load
    replay_get_info replay_get_frame_count replay_get_event_count replay_get_duration
    replay_seek_to_frame replay_seek_to_time)

set(ENGINE_RS_REPLAY_C_REFERENCE_SOURCES
    src/engine/gameplay/replay_system.c)

# src/engine/gameplay/cinematics.c, now provided by rust/engine_gameplay_cinematics.
# One process-wide sequence table and one playing sequence, so the parity
# driver runs the two sides in two phases per seed.
set(ENGINE_RS_CINEMATICS_SYMBOLS
    cinematic_init cinematic_shutdown cinematic_create_sequence cinematic_add_shot
    cinematic_add_actor cinematic_add_trigger cinematic_add_action cinematic_play_sequence
    cinematic_stop_sequence cinematic_is_playing cinematic_update cinematic_update_actor
    cinematic_check_trigger cinematic_execute_action cinematic_skip_sequence
    cinematic_set_skippable cinematic_get_current_sequence cinematic_find_sequence
    cinematic_get_current_camera cinematic_get_progress cinematic_get_info)

set(ENGINE_RS_CINEMATICS_C_REFERENCE_SOURCES
    src/engine/gameplay/cinematics.c)

# src/engine/core/containers/hashmap.c, now provided by rust/engine_core_hashmap.
set(ENGINE_RS_CORE_HASHMAP_SYMBOLS
    hashmap_create hashmap_destroy hashmap_insert hashmap_get hashmap_remove
    hashmap_contains hashmap_clear hashmap_size hashmap_rehash hash_string
    equals_string hashmap_insert_string hashmap_get_string)

set(ENGINE_RS_CORE_HASHMAP_C_REFERENCE_SOURCES
    src/engine/core/containers/hashmap.c)

# src/engine/core/string_utils.c, now provided by rust/engine_core_string,
# except string_format (variadic), which moved to src/engine/core/string_format.c.
set(ENGINE_RS_CORE_STRING_SYMBOLS
    string_duplicate string_concat string_concat_n string_equals
    string_equals_case_insensitive string_substring string_find_char
    string_find_substring string_split string_trim string_to_lower
    string_to_upper string_length string_hash string_free_array string_format)

set(ENGINE_RS_CORE_STRING_C_REFERENCE_SOURCES
    src/engine/core/string_utils.c)

# src/engine/core/utils.c: the array and error helpers are now provided by
# rust/engine_core_utils. The clock and stopwatch functions moved to
# src/engine/core/clock.c and stay in C.
set(ENGINE_RS_CORE_UTILS_SYMBOLS
    array_shuffle array_bsearch error_code_to_string)

set(ENGINE_RS_CORE_UTILS_C_REFERENCE_SOURCES
    src/engine/core/utils.c)

# src/engine/platform/time_system.c, now provided by
# rust/engine_platform_time_system.
set(ENGINE_RS_PLATFORM_TIME_SYSTEM_SYMBOLS
    time_system_init time_system_shutdown time_system_update
    time_system_pause time_system_resume time_system_set_time_scale
    time_system_set_slow_motion time_system_get_delta_time
    time_system_get_fixed_delta_time time_system_get_time
    time_system_get_total_time time_system_get_fps
    time_system_get_interpolation_factor time_system_is_paused
    time_get_high_res_time time_get_elapsed_seconds time_get_current_ms
    get_time_nanos nanos_to_ms time_get_timestamp time_format_timestamp)

set(ENGINE_RS_PLATFORM_TIME_SYSTEM_C_REFERENCE_SOURCES
    src/engine/platform/time_system.c)

# src/engine/scripting/script_system.c, now provided by
# rust/engine_scripting_script_system. One process-wide command and variable
# table, so the parity driver runs each operation on the C side, then on the
# Rust side, and compares return values, stdout, logger calls and callbacks.
set(ENGINE_RS_SCRIPTING_SCRIPT_SYSTEM_SYMBOLS
    ScriptSystem_Init ScriptSystem_Shutdown ScriptSystem_Update
    ScriptSystem_RunString ScriptSystem_RegisterCommand
    ScriptSystem_GetVar ScriptSystem_SetVar)

set(ENGINE_RS_SCRIPTING_SCRIPT_SYSTEM_C_REFERENCE_SOURCES
    src/engine/scripting/script_system.c)

# src/engine/ui/core/ui_layout_engine.c, now provided by
# rust/engine_ui_layout_engine. The module only calls the C allocator,
# printf, fmaxf and clock, so the parity reference needs no dependency
# sources.
set(ENGINE_RS_UI_LAYOUT_ENGINE_SYMBOLS
    ui_layout_engine_create ui_layout_engine_destroy
    ui_layout_engine_set_viewport ui_layout_engine_set_dpi_scale
    ui_layout_element_create ui_layout_element_destroy
    ui_layout_element_add_child ui_layout_element_remove_child
    ui_layout_measure ui_element_compute_desired_size
    ui_layout_arrange ui_element_arrange_children ui_layout_invalidate
    ui_calculate_content_size ui_calculate_border_box_size
    ui_get_horizontal_spacing ui_get_vertical_spacing ui_apply_box_sizing
    ui_element_set_anchor_preset ui_element_set_anchor
    ui_get_anchor_preset_config ui_element_apply_anchor_layout
    ui_element_set_dock ui_element_apply_dock_layout
    ui_layout_engine_add_breakpoint ui_layout_engine_get_active_breakpoint
    ui_layout_engine_update_breakpoint
    ui_clamp_size ui_element_needs_layout ui_layout_clear_measure_cache
    ui_layout_engine_set_caching ui_layout_engine_set_profiling
    ui_layout_engine_set_debug ui_layout_engine_get_stats
    ui_layout_print_tree ui_layout_print_element)

set(ENGINE_RS_UI_LAYOUT_ENGINE_C_REFERENCE_SOURCES
    src/engine/ui/core/ui_layout_engine.c)

# src/engine/geometry/lod/lod_generator.c, now provided by
# rust/engine_geometry_lod_generator. Mesh allocation stays in C
# (geometry/mesh.c: mesh_create, mesh_allocate_buffers, mesh_set_vertices,
# mesh_set_indices, mesh_calculate_bounds, mesh_destroy); the parity test
# links mesh.c once for both sides.
set(ENGINE_RS_GEOMETRY_LOD_GENERATOR_SYMBOLS
    lod_generate_chain lod_generate_chain_advanced lod_get_default_config
    lod_chain_destroy qem_simplify qem_simplify_advanced)

set(ENGINE_RS_GEOMETRY_LOD_GENERATOR_C_REFERENCE_SOURCES
    src/engine/geometry/lod/lod_generator.c)

# src/engine/rendering/core/mesh.c, now provided by
# rust/engine_rendering_core_mesh. mesh_init/mesh_free allocate and release the
# vertex and index arrays with the C library's calloc/free (C code fills and
# frees them too). The file makes no GPU calls.
set(ENGINE_RS_RENDERING_MESH_SYMBOLS
    mesh_init mesh_free mesh_optimize_vertex_cache)

set(ENGINE_RS_RENDERING_MESH_C_REFERENCE_SOURCES
    src/engine/rendering/core/mesh.c)

# src/engine/ui/layout/constraint_layout.c, now provided by
# rust/engine_ui_constraint_layout. The module only calls the C allocator and
# printf, so the parity reference needs no dependency sources.
set(ENGINE_RS_UI_CONSTRAINT_LAYOUT_SYMBOLS
    constraint_layouter_create constraint_layouter_destroy
    constraint_layouter_set_epsilon constraint_layouter_set_max_iterations
    constraint_layouter_enable_debug
    constraint_element_create constraint_element_destroy
    constraint_element_add_child constraint_element_remove_child
    constraint_element_set_bounds constraint_element_set_intrinsic_size
    constraint_element_set_margin constraint_element_set_padding
    constraint_element_set_visible
    constraint_add_equal constraint_add_less_than_or_equal
    constraint_add_greater_than_or_equal
    constraint_add_constant_equal constraint_add_constant_less_than_or_equal
    constraint_add_constant_greater_than_or_equal
    constraint_add_linear constraint_remove
    constraint_layout_solve constraint_element_get_layout
    constraint_element_invalidate constraint_layouter_invalidate_all
    constraint_layout_is_cached constraint_layout_cache_clear
    constraint_layouter_get_stats constraint_layouter_get_constraint_count
    constraint_layouter_get_variable_count constraint_layouter_get_element_count
    constraint_layouter_print_state constraint_element_print_layout)

set(ENGINE_RS_UI_CONSTRAINT_LAYOUT_C_REFERENCE_SOURCES
    src/engine/ui/layout/constraint_layout.c)

# src/engine/geometry/mesh.c, now provided by rust/engine_geometry_mesh. The
# port allocates with the C library's calloc/realloc/free (C callers such as
# lod_generator.c and mesh_loader.c free meshes and arrays) and prints through
# C printf with the C format strings. mesh_upload/mesh_unload were never wired
# to a GPU backend in C and still only print a warning.
set(ENGINE_RS_GEOMETRY_MESH_SYMBOLS
    mesh_create mesh_destroy mesh_allocate_buffers mesh_set_vertices
    mesh_set_indices mesh_add_submesh mesh_clear_submeshes mesh_set_material
    mesh_calculate_bounds mesh_calculate_normals mesh_calculate_tangents
    mesh_upload mesh_unload mesh_print_stats mesh_validate)

set(ENGINE_RS_GEOMETRY_MESH_C_REFERENCE_SOURCES
    src/engine/geometry/mesh.c)

# src/engine/scene/world_building/weather/weather_system.c, now provided by
# rust/engine_world_weather_system. The port calls the C library's calloc and
# fminf and the engine's unified_memory_free (UNIFIED_FREE in
# weather_manager_shutdown), like the C code.
set(ENGINE_RS_WORLD_WEATHER_SYSTEM_SYMBOLS
    cloud_weather_map cloud_temporal_reprojection cloud_render
    precipitation_init precipitation_update precipitation_emit
    precipitation_simulate precipitation_render precipitation_collision
    precipitation_splash precipitation_accumulation
    lightning_generate_bolt lightning_subdivide lightning_render
    lightning_flash lightning_thunder_delay lightning_damage
    weather_manager_init weather_manager_shutdown weather_manager_update
    weather_manager_set_weather weather_manager_transition_to
    weather_manager_random_weather weather_manager_get_at_position)

set(ENGINE_RS_WORLD_WEATHER_SYSTEM_C_REFERENCE_SOURCES
    src/engine/scene/world_building/weather/weather_system.c)

# src/engine/core/initialization/private/init_sequence.c, now provided by
# rust/engine_core_init_sequence. The driver stubs and records every C
# function the sequence calls (logger, error recovery, platform, subsystem
# registry) and compares the C and Rust event streams per operation.
set(ENGINE_RS_CORE_INIT_SEQUENCE_SYMBOLS
    engine_init engine_shutdown engine_is_running
    engine_register_error_handler)

set(ENGINE_RS_CORE_INIT_SEQUENCE_C_REFERENCE_SOURCES
    src/engine/core/initialization/private/init_sequence.c)

# src/engine/lighting/lumen/surface_cache/surface_atlas.c, now provided by
# rust/engine_lighting_surface_atlas. It calls lighting_lightmap_packer_init /
# _shutdown (declared in lightmap_packer.h, defined nowhere yet, as for the C
# original) and unified_logger_log, all as C externs.
set(ENGINE_RS_LIGHTING_SURFACE_ATLAS_SYMBOLS
    surface_atlas_init surface_atlas_shutdown surface_atlas_allocate)

set(ENGINE_RS_LIGHTING_SURFACE_ATLAS_C_REFERENCE_SOURCES
    src/engine/lighting/lumen/surface_cache/surface_atlas.c)

# src/engine/audio/audio_core.c, now provided by rust/engine_audio_core.
# audio_core_init resets the state, so the parity driver runs every seed in
# one process and compares each operation's log, return values, probes and
# mixed samples of the C and Rust sides.
set(ENGINE_RS_AUDIO_CORE_SYMBOLS
    audio_core_init audio_core_shutdown audio_core_load_sound
    audio_core_generate_test_tone audio_core_play_sfx audio_core_stop_sound
    audio_core_set_sound_volume audio_core_set_sound_pitch
    audio_core_set_sound_pan audio_core_mix audio_core_update
    audio_core_set_master_volume audio_core_get_master_volume
    audio_core_set_sfx_volume audio_core_get_sfx_volume
    audio_core_set_music_volume audio_core_get_music_volume
    audio_core_is_initialized audio_core_get_playing_count
    audio_core_stop_all_sounds audio_core_pause_all audio_core_resume_all)

set(ENGINE_RS_AUDIO_CORE_C_REFERENCE_SOURCES
    src/engine/audio/audio_core.c)

# src/engine/geometry/lod/lod_system.c, now provided by
# rust/engine_geometry_lod_system. Chain building and destruction stay in C
# (lod_generator.c: lod_generate_chain, lod_generate_chain_advanced,
# lod_chain_destroy); the parity driver stubs them and records every call.
set(ENGINE_RS_GEOMETRY_LOD_SYSTEM_SYMBOLS
    lod_system_init lod_system_shutdown lod_system_register_mesh
    lod_system_unregister_mesh lod_system_generate_lods
    lod_system_generate_lods_simple lod_system_select_lod
    lod_system_get_current_lod lod_system_set_lod_chain lod_system_get_lod_chain
    lod_system_set_global_hysteresis lod_system_set_global_bias
    lod_system_force_lod_level lod_system_disable_force_lod
    lod_system_get_statistics lod_system_print_statistics
    lod_system_print_mesh_info)

set(ENGINE_RS_GEOMETRY_LOD_SYSTEM_C_REFERENCE_SOURCES
    src/engine/geometry/lod/lod_system.c)

# src/engine/geometry/mesh_primitives.c, now provided by
# rust/engine_geometry_mesh_primitives. The port allocates with the C
# library's calloc (callers free the mesh) and calls its sinf/cosf, so the
# meshes match the C ones bit for bit.
set(ENGINE_RS_GEOMETRY_MESH_PRIMITIVES_SYMBOLS
    mesh_create_cube mesh_create_sphere mesh_create_cylinder
    mesh_create_plane mesh_create_cone mesh_create_torus)

set(ENGINE_RS_GEOMETRY_MESH_PRIMITIVES_C_REFERENCE_SOURCES
    src/engine/geometry/mesh_primitives.c)

# src/engine/core/hot_reload.c, now provided by rust/engine_core_hot_reload.
# The OS calls (stat, dlopen, dlclose, dlsym, dlerror, usleep) stay C calls;
# the parity driver stubs and records them for both sides.
set(ENGINE_RS_CORE_HOT_RELOAD_SYMBOLS
    hot_reload_init hot_reload_shutdown hot_reload_update
    hot_reload_register_module hot_reload_check_module hot_reload_get_symbol
    hot_reload_save_state hot_reload_restore_state)

set(ENGINE_RS_CORE_HOT_RELOAD_C_REFERENCE_SOURCES
    src/engine/core/hot_reload.c)

# src/engine/core/resource/asset_manager.c, now provided by
# rust/engine_core_asset_manager. The VFS, the instance registry
# (core/resource/asset_instance.c) and the logger stay in C.
set(ENGINE_RS_CORE_ASSET_MANAGER_SYMBOLS
    asset_manager_create asset_manager_destroy asset_manager_load
    asset_manager_get asset_manager_unload asset_manager_retain
    asset_manager_release asset_manager_register_asset asset_manager_preload
    asset_manager_report asset_manager_enable_hot_reload
    asset_manager_disable_hot_reload asset_manager_register_reload_callback
    asset_manager_reload_asset asset_manager_update asset_manager_preload_async
    asset_manager_set_lod_config asset_manager_enable_lod
    asset_manager_get_mesh_lod asset_manager_get_texture_lod
    asset_manager_create_instance asset_manager_destroy_instance
    asset_manager_get_instance asset_manager_get_instances_for_asset)

set(ENGINE_RS_CORE_ASSET_MANAGER_C_REFERENCE_SOURCES
    src/engine/core/resource/asset_manager.c)

# src/engine/tools/analytics.c, now provided by rust/engine_tools_analytics.
# The logger and time() stay in C; the parity driver replaces both with
# recording stubs (time with a scripted clock) that serve both sides.
set(ENGINE_RS_TOOLS_ANALYTICS_SYMBOLS
    analytics_init analytics_shutdown analytics_set_enabled
    analytics_set_offline_mode analytics_track_event
    analytics_track_player_action analytics_track_performance_metric
    analytics_track_error analytics_track_session_start
    analytics_track_session_end analytics_update_session_duration
    analytics_update_fps analytics_update_memory_usage
    analytics_update_gpu_usage analytics_track_quest_completion
    analytics_track_item_usage analytics_track_death analytics_track_level_up
    analytics_add_heatmap_point analytics_upload_events
    analytics_process_offline_cache analytics_get_performance_metrics
    analytics_get_engagement_metrics analytics_get_event_count
    analytics_ab_test_init analytics_ab_track_conversion
    analytics_ab_get_variant)

set(ENGINE_RS_TOOLS_ANALYTICS_C_REFERENCE_SOURCES
    src/engine/tools/analytics.c)

# src/engine/lighting/lumen/surface_cache/card_placement.c, now provided by
# rust/engine_lighting_card_placement. Its only outside call is libc puts
# (debug_print).
set(ENGINE_RS_LIGHTING_CARD_PLACEMENT_SYMBOLS
    lumen_card_placement_init lumen_card_placement_shutdown
    lumen_card_placement_create lumen_card_placement_destroy
    lumen_card_placement_update lumen_card_placement_is_valid
    lumen_card_placement_get_info lumen_card_placement_mark_dirty
    lumen_card_placement_process_pending lumen_card_placement_get_count
    lumen_card_placement_get_memory_usage lumen_card_placement_debug_print)

set(ENGINE_RS_LIGHTING_CARD_PLACEMENT_C_REFERENCE_SOURCES
    src/engine/lighting/lumen/surface_cache/card_placement.c)

# src/engine/lighting/lumen/surface_cache/surface_card.c, now provided by
# rust/engine_lighting_surface_card. Its only outside call is libc printf.
set(ENGINE_RS_LIGHTING_SURFACE_CARD_SYMBOLS
    lumen_surface_card_init lumen_surface_card_shutdown
    lumen_surface_card_create lumen_surface_card_destroy
    lumen_surface_card_generate_for_mesh lumen_surface_card_update
    lumen_surface_card_is_valid lumen_surface_card_get_info
    lumen_surface_card_mark_dirty lumen_surface_card_process_pending
    lumen_surface_card_get_count lumen_surface_card_get_memory_usage
    lumen_surface_card_debug_print)

set(ENGINE_RS_LIGHTING_SURFACE_CARD_C_REFERENCE_SOURCES
    src/engine/lighting/lumen/surface_cache/surface_card.c)

# src/engine/ui/ui_animation.c, now provided by rust/engine_ui_animation.
# The widget base (widget.c), the unified allocator and logger, and libm
# (powf, sinf) stay in C; the parity driver stubs all but libm and records
# every call on both sides.
set(ENGINE_RS_UI_ANIMATION_SYMBOLS
    ui_animation_init ui_animation_shutdown ui_animation_update
    ui_animation_create ui_animation_destroy ui_animation_destroy_all
    ui_animation_chain ui_animation_set_float ui_animation_set_vec2
    ui_animation_set_vec4 ui_animation_set_easing ui_animation_set_bezier_curve
    ui_animation_bind_float ui_animation_bind_vec2 ui_animation_bind_vec4
    ui_animation_add_keyframe_float ui_animation_add_keyframe_vec2
    ui_animation_add_keyframe_vec4 ui_animation_set_delay ui_animation_set_loop
    ui_animation_set_callback ui_animation_play ui_animation_stop
    ui_animation_pause ui_animation_resume ui_animation_cancel
    ui_animate_fade ui_animate_move ui_animate_resize ui_transition_screen)

set(ENGINE_RS_UI_ANIMATION_C_REFERENCE_SOURCES
    src/engine/ui/ui_animation.c)

# src/engine/lighting/cascades/cascade_resolution.c, now provided by
# rust/engine_lighting_cascade_resolution. Its only outside call is libm ceilf.
set(ENGINE_RS_LIGHTING_CASCADE_RESOLUTION_SYMBOLS
    cascade_calculate_resolution cascade_calculate_texel_density
    cascade_apply_quality_preset)

set(ENGINE_RS_LIGHTING_CASCADE_RESOLUTION_C_REFERENCE_SOURCES
    src/engine/lighting/cascades/cascade_resolution.c)

# src/engine/core/initialization/private/subsystem_manager.c, now provided by
# rust/engine_core_subsystem_manager. One process-wide table with no reset, so
# the parity driver runs each seed in a fresh child process and compares the
# recorded logger, callback and lookup streams of the C and Rust sides.
set(ENGINE_RS_CORE_SUBSYSTEM_MANAGER_SYMBOLS
    subsystem_registry_register subsystem_registry_initialize_all
    subsystem_registry_shutdown_all subsystem_registry_update_all
    subsystem_registry_get)

set(ENGINE_RS_CORE_SUBSYSTEM_MANAGER_C_REFERENCE_SOURCES
    src/engine/core/initialization/private/subsystem_manager.c)

# src/engine/environment/atmosphere/sky/atmosphere_lut.c, now provided by
# rust/engine_env_atmosphere_lut (off Apple only; on Apple the crate exports
# nothing and Engine keeps the C file). The scattering physics and the LUT
# parameterization stay in C: both sides of the parity test call the same real
# code, so those two files are in the reference list but their names are not
# renamed.
set(ENGINE_RS_ENV_ATMOSPHERE_LUT_SYMBOLS
    atmosphere_lut_init atmosphere_lut_shutdown
    atmosphere_lut_generate_transmittance atmosphere_lut_generate_sky_view
    atmosphere_lut_version atmosphere_lut_memory_bytes
    atmosphere_lut_transmittance_size atmosphere_lut_sky_view_size
    atmosphere_lut_transmittance_data atmosphere_lut_sky_view_data
    atmosphere_lut_sample_transmittance atmosphere_lut_sample_sky_view)

set(ENGINE_RS_ENV_ATMOSPHERE_LUT_C_REFERENCE_SOURCES
    src/engine/environment/atmosphere/sky/atmosphere_lut.c
    src/engine/environment/atmosphere/sky/atmosphere_lut_parameterization.c
    src/engine/environment/atmosphere/sky/atmosphere_scattering.c)

# src/engine/environment/landscape_spline.c (and its byte-identical copy
# src/engine/environment/landscape/landscape_spline.c), now provided by
# rust/engine_env_landscape_spline. The port allocates with the C library's
# calloc/free, so either side can release a spline from the other.
set(ENGINE_RS_ENV_LANDSCAPE_SPLINE_SYMBOLS
    landscape_spline_create landscape_spline_add_point landscape_spline_destroy
    landscape_spline_eval_position landscape_spline_eval_tangent
    landscape_spline_generate_mesh)

set(ENGINE_RS_ENV_LANDSCAPE_SPLINE_C_REFERENCE_SOURCES
    src/engine/environment/landscape_spline.c)

# src/engine/environment/season_system.c, now provided by
# rust/engine_env_season_system. The port prints its messages through the C
# library's puts, so they share the C stdout stream.
set(ENGINE_RS_ENV_SEASON_SYSTEM_SYMBOLS
    season_system_init season_system_update get_current_season)

set(ENGINE_RS_ENV_SEASON_SYSTEM_C_REFERENCE_SOURCES
    src/engine/environment/season_system.c)

# src/engine/effects/svg_particles/svg_particle_system.c, now provided by
# rust/engine_effects_svg_particle_system. It calls only the C library
# (malloc, calloc, free, rand); the renderer (svg_particle_renderer.c) stays
# in C and reads the structs, which keep the C layout.
set(ENGINE_RS_EFFECTS_SVG_PARTICLE_SYSTEM_SYMBOLS
    svg_particle_system_create svg_particle_system_destroy
    svg_particle_emitter_create svg_particle_emitter_destroy
    svg_particle_system_add_emitter svg_particle_emitter_start
    svg_particle_emitter_stop svg_particle_system_update
    svg_particle_emitter_set_position svg_particle_emitter_burst
    svg_particle_emitter_get_active_count svg_particle_emitter_get_particles)

set(ENGINE_RS_EFFECTS_SVG_PARTICLE_SYSTEM_C_REFERENCE_SOURCES
    src/engine/effects/svg_particles/svg_particle_system.c)

# src/engine/environment/procedural/procedural_foliage.c, now provided by
# rust/engine_env_procedural_foliage. The port calls the C library's
# srand/rand/acosf/calloc, so both sides draw the same numbers.
set(ENGINE_RS_ENV_PROCEDURAL_FOLIAGE_SYMBOLS
    foliage_spawner_create foliage_spawner_add_type foliage_spawner_simulate)

set(ENGINE_RS_ENV_PROCEDURAL_FOLIAGE_C_REFERENCE_SOURCES
    src/engine/environment/procedural/procedural_foliage.c)

# src/engine/scripting/visual_scripting.c, now provided by
# rust/engine_scripting_visual. The graph structs keep the C layout; the
# parity driver compares every field, the allocator calls and the stdout /
# stderr trace.
set(ENGINE_RS_SCRIPTING_VISUAL_SYMBOLS
    vs_graph_create vs_graph_destroy vs_graph_add_node vs_graph_connect
    vs_graph_execute)

set(ENGINE_RS_SCRIPTING_VISUAL_C_REFERENCE_SOURCES
    src/engine/scripting/visual_scripting.c)

# src/engine/lighting/light_system.c, now provided by
# rust/engine_lighting_light_system. Its only outside call is libc printf.
set(ENGINE_RS_LIGHTING_LIGHT_SYSTEM_SYMBOLS
    light_system_init light_system_shutdown light_system_update
    light_system_create_light light_system_destroy_light
    light_system_get_light light_system_get_all_lights light_system_prune)

set(ENGINE_RS_LIGHTING_LIGHT_SYSTEM_C_REFERENCE_SOURCES
    src/engine/lighting/light_system.c)

# src/engine/ui/modal_manager.c, now provided by rust/engine_ui_modal_manager.
# The unified allocator and the logger stay in C; the parity driver stubs them
# and records every call on both sides.
set(ENGINE_RS_UI_MODAL_MANAGER_SYMBOLS
    modal_manager_get_global modal_manager_create modal_manager_destroy
    modal_manager_init_global modal_manager_shutdown_global modal_manager_push
    modal_manager_pop modal_manager_get_top modal_manager_get_count
    modal_manager_has_active_modal modal_manager_remove modal_manager_clear
    modal_manager_set_backdrop_color modal_manager_set_backdrop_opacity
    modal_manager_set_backdrop_visible modal_manager_set_backdrop_intercept_events
    modal_manager_set_animation_speed modal_manager_handle_event
    modal_manager_update modal_manager_allocate_z_index
    modal_manager_set_base_z_index modal_manager_set_z_index_step
    modal_manager_render_backdrop modal_manager_render_dialogs
    modal_manager_is_blocking_input modal_manager_get_backdrop_fade
    modal_manager_get_top_z_index)

set(ENGINE_RS_UI_MODAL_MANAGER_C_REFERENCE_SOURCES
    src/engine/ui/modal_manager.c)

# src/engine/ui/widgets/button.c, now provided by rust/engine_ui_button.
# (ui_button.c is a separate, larger widget with ui_button_* names; it stays
# in C.) The widget base and UI event helpers (widget.c), the unified
# allocator and the logger stay in C; the parity driver stubs them and
# records every call on both sides.
set(ENGINE_RS_UI_BUTTON_SYMBOLS
    button_create button_set_label button_set_on_click button_set_colors
    button_set_text_colors)

set(ENGINE_RS_UI_BUTTON_C_REFERENCE_SOURCES
    src/engine/ui/widgets/button.c)

# src/engine/ui/widgets/scroll_view.c, now provided by rust/engine_ui_scroll_view.
# The widget base (widget.c), the unified allocator and the logger stay in C;
# the parity driver stubs them and records every call on both sides.
set(ENGINE_RS_UI_SCROLL_VIEW_SYMBOLS
    scroll_view_create scroll_view_set_content scroll_view_get_content
    scroll_view_set_scroll_offset scroll_view_get_scroll_offset
    scroll_view_set_show_scrollbars scroll_view_get_show_scrollbars
    scroll_view_scroll_to scroll_view_scroll_by)

set(ENGINE_RS_UI_SCROLL_VIEW_C_REFERENCE_SOURCES
    src/engine/ui/widgets/scroll_view.c)

# src/engine/ui/ui_atlas.c, now provided by rust/engine_ui_atlas. The unified
# allocator and logger and the HashMap (rust/engine_core_hashmap) stay where
# they are; the parity driver stubs them and records every call on both sides.
set(ENGINE_RS_UI_ATLAS_SYMBOLS
    ui_atlas_create ui_atlas_destroy ui_atlas_clear ui_atlas_resize
    ui_atlas_get_width ui_atlas_get_height ui_atlas_get_texture_id
    ui_atlas_get_data ui_atlas_alloc ui_atlas_set_region_data
    ui_atlas_get_glyph ui_atlas_add_glyph ui_atlas_debug_save)

set(ENGINE_RS_UI_ATLAS_C_REFERENCE_SOURCES
    src/engine/ui/ui_atlas.c)

# src/engine/ui/widgets/combobox.c, now provided by rust/engine_ui_combobox.
# The widget base (widget.c) and the unified allocator stay in C; the parity
# driver stubs them and records every call on both sides.
set(ENGINE_RS_UI_COMBOBOX_SYMBOLS
    combobox_create combobox_add_item combobox_remove_item combobox_clear_items
    combobox_select_index combobox_get_selected_index combobox_get_selected_text
    combobox_set_on_select combobox_set_max_height combobox_toggle)

set(ENGINE_RS_UI_COMBOBOX_C_REFERENCE_SOURCES
    src/engine/ui/widgets/combobox.c)

# src/engine/ui/widgets/tab_widget.c, now provided by rust/engine_ui_tab_widget.
# The widget base (widget.c), the button (button.c), the unified allocator and
# the logger stay in C; the parity driver stubs them and records every call on
# both sides.
set(ENGINE_RS_UI_TAB_WIDGET_SYMBOLS
    tab_widget_create tab_widget_add_tab tab_widget_set_active_tab
    tab_widget_get_active_tab)

set(ENGINE_RS_UI_TAB_WIDGET_C_REFERENCE_SOURCES
    src/engine/ui/widgets/tab_widget.c)

# src/engine/ui/widgets/context_menu.c, now provided by
# rust/engine_ui_context_menu. The widget base (widget.c), the button widget
# (ui_button.c), the unified allocator and the logger stay in C; the parity
# driver stubs them and records every call on both sides.
set(ENGINE_RS_UI_CONTEXT_MENU_SYMBOLS
    ui_context_menu_create ui_context_menu_destroy ui_context_menu_add_item
    ui_context_menu_add_separator ui_context_menu_set_callback
    ui_context_menu_show ui_context_menu_hide ui_context_menu_is_visible)

set(ENGINE_RS_UI_CONTEXT_MENU_C_REFERENCE_SOURCES
    src/engine/ui/widgets/context_menu.c)

# src/engine/ui/widgets/slider.c, now provided by rust/engine_ui_slider.
# The widget base (widget.c), the unified allocator and the logger stay in C;
# the parity driver stubs them and records every call on both sides.
set(ENGINE_RS_UI_SLIDER_SYMBOLS
    ui_slider_create ui_slider_destroy ui_slider_set_value ui_slider_get_value
    ui_slider_set_range ui_slider_set_step ui_slider_set_orientation
    ui_slider_set_colors ui_slider_set_handle_size ui_slider_set_on_value_changed
    ui_slider_get_widget)

set(ENGINE_RS_UI_SLIDER_C_REFERENCE_SOURCES
    src/engine/ui/widgets/slider.c)

# src/engine/ui/widgets/text_field.c, now provided by rust/engine_ui_text_field.
# The widget base (widget.c) and the unified allocator stay in C; the parity
# driver stubs them and records every call on both sides.
set(ENGINE_RS_UI_TEXT_FIELD_SYMBOLS
    text_field_create text_field_set_text text_field_get_text
    text_field_set_placeholder text_field_set_cursor_position
    text_field_get_cursor_position text_field_select_range)

set(ENGINE_RS_UI_TEXT_FIELD_C_REFERENCE_SOURCES
    src/engine/ui/widgets/text_field.c)

# src/engine/ui/widgets/radio_button.c, now provided by rust/engine_ui_radio_button.
# The widget base (widget.c), the unified allocator and the logger stay in C;
# the parity driver stubs them and records every call on both sides.
set(ENGINE_RS_UI_RADIO_BUTTON_SYMBOLS
    ui_radio_button_create ui_radio_button_destroy ui_radio_button_set_selected
    ui_radio_button_is_selected ui_radio_button_set_group ui_radio_button_set_label
    ui_radio_button_set_colors ui_radio_button_set_circle_size
    ui_radio_button_set_on_selected ui_radio_button_get_widget)

set(ENGINE_RS_UI_RADIO_BUTTON_C_REFERENCE_SOURCES
    src/engine/ui/widgets/radio_button.c)

# src/engine/ui/layout/layout_solver.c, now provided by rust/engine_ui_layout_solver.
# The port calls the flexbox and grid layouts, the invalidation system, the
# clock and the logger by their C names; in Engine they come from the C
# objects. The parity test compiles the C dependencies once, un-renamed, so
# the C solver and the Rust port call the same code.
set(ENGINE_RS_UI_LAYOUT_SOLVER_SYMBOLS
    layout_solver_create layout_solver_destroy
    layout_solver_set_invalidation_system layout_solver_set_debug
    layout_solver_solve layout_solver_update
    layout_solver_reset_stats layout_solver_get_stats)

set(ENGINE_RS_UI_LAYOUT_SOLVER_C_REFERENCE_SOURCES
    src/engine/ui/layout/layout_solver.c)

set(ENGINE_RS_UI_LAYOUT_SOLVER_C_DEPENDENCY_SOURCES
    src/engine/ui/layout/flexbox_layout.c
    src/engine/ui/layout/grid_layout.c
    src/engine/ui/layout/layout_invalidation.c)

# src/engine/ui/widgets/checkbox.c, now provided by rust/engine_ui_checkbox.
# The widget base (widget.c), the unified allocator and the logger stay in C;
# the parity driver stubs them and records every call on both sides.
set(ENGINE_RS_UI_CHECKBOX_SYMBOLS
    ui_checkbox_create ui_checkbox_destroy ui_checkbox_set_checked
    ui_checkbox_is_checked ui_checkbox_toggle ui_checkbox_set_label
    ui_checkbox_set_colors ui_checkbox_set_box_size ui_checkbox_set_on_toggled
    ui_checkbox_get_widget)

set(ENGINE_RS_UI_CHECKBOX_C_REFERENCE_SOURCES
    src/engine/ui/widgets/checkbox.c)

# src/engine/scripting/console.c, now provided by rust/engine_scripting_console.
# One process-wide console, so the parity driver runs each operation on the C
# side, then on the Rust side, and compares the recorded call streams.
set(ENGINE_RS_SCRIPTING_CONSOLE_SYMBOLS
    console_init console_shutdown console_update console_render
    console_register_command console_execute console_print console_print_error
    console_clear console_is_visible console_toggle)

set(ENGINE_RS_SCRIPTING_CONSOLE_C_REFERENCE_SOURCES
    src/engine/scripting/console.c)

# src/engine/ui/widgets/progressbar.c, now provided by rust/engine_ui_progressbar.
# The widget base (widget.c), the memory allocator and the logger stay in C; the
# parity driver stubs and records them for both sides.
set(ENGINE_RS_UI_PROGRESSBAR_SYMBOLS
    ui_progressbar_create ui_progressbar_destroy ui_progressbar_set_value
    ui_progressbar_get_value ui_progressbar_set_fraction ui_progressbar_set_range
    ui_progressbar_set_indeterminate ui_progressbar_set_colors
    ui_progressbar_set_show_text ui_progressbar_set_text_color
    ui_progressbar_get_widget)

set(ENGINE_RS_UI_PROGRESSBAR_C_REFERENCE_SOURCES
    src/engine/ui/widgets/progressbar.c)

# src/engine/core/config.c: the game configuration (defaults, clamping, INI
# load and save) is now provided by rust/engine_core_config.
set(ENGINE_RS_CORE_CONFIG_SYMBOLS
    config_set_defaults config_validate config_load config_save
    config_reload_if_modified config_merge)

set(ENGINE_RS_CORE_CONFIG_C_REFERENCE_SOURCES
    src/engine/core/config.c)

# engine_rs_add_parity_test(<name> SOURCE <test.c> C_SOURCES <c files...>
#                           SYMBOLS <names...> [STRICT])
#
# Builds the original C sources with every name in SYMBOLS renamed to
# c_ref_<name>, links them into <test.c> next to engine_rs (which exports the
# original names), and registers the test with the `rust` and `parity` labels.
# STRICT builds the C reference with -ffp-contract=off and defines
# PARITY_STRICT=1, so results must match bit for bit. REPORT_ONLY prints the
# comparison but always passes (PARITY_REPORT_ONLY=1).
function(engine_rs_add_parity_test name)
    cmake_parse_arguments(P "STRICT;REPORT_ONLY" "SOURCE" "C_SOURCES;SYMBOLS" ${ARGN})
    set(renames "")
    foreach(sym IN LISTS P_SYMBOLS)
        list(APPEND renames "${sym}=c_ref_${sym}")
    endforeach()
    set(include_dirs
        ${CMAKE_SOURCE_DIR}/src/engine/include
        ${CMAKE_SOURCE_DIR}/src/engine
        ${CMAKE_SOURCE_DIR}/src)

    add_library(${name}_c_reference OBJECT ${P_C_SOURCES})
    target_include_directories(${name}_c_reference PRIVATE ${include_dirs})
    target_compile_definitions(${name}_c_reference PRIVATE ${renames})
    if(P_STRICT)
        target_compile_options(${name}_c_reference PRIVATE -ffp-contract=off)
        set(strict 1)
    else()
        set(strict 0)
    endif()

    add_executable(${name} ${P_SOURCE} $<TARGET_OBJECTS:${name}_c_reference>)
    target_include_directories(${name} PRIVATE ${include_dirs})
    if(P_REPORT_ONLY)
        set(report_only 1)
    else()
        set(report_only 0)
    endif()
    target_compile_definitions(${name} PRIVATE PARITY_STRICT=${strict} PARITY_REPORT_ONLY=${report_only})
    target_link_libraries(${name} PRIVATE engine_rs m)
    add_test(NAME ${name} COMMAND ${name})
    set_tests_properties(${name} PROPERTIES LABELS "rust;parity")
endfunction()
