//! The C engine links this crate as `libengine_rs.a`.
//!
//! Each module crate defines its `extern "C"` functions under the names the C
//! headers already declare. Re-exporting them here makes them part of this
//! static library. Add a line per module as modules move to Rust.

pub use engine_core_config as core_config;
pub use engine_core_hashmap as core_hashmap;
pub use engine_core_string as core_string;
pub use engine_core_utils as core_utils;
pub use engine_ecs as ecs;
pub use engine_ecs_mass_system as ecs_mass_system;
pub use engine_effects_svg_particle_system as effects_svg_particle_system;
pub use engine_env_atmosphere_lut as env_atmosphere_lut;
pub use engine_env_landscape_spline as env_landscape_spline;
pub use engine_env_procedural_foliage as env_procedural_foliage;
pub use engine_env_season_system as env_season_system;
pub use engine_gameplay_abilities as gameplay_abilities;
pub use engine_gameplay_cinematics as gameplay_cinematics;
pub use engine_gameplay_combat as gameplay_combat;
pub use engine_gameplay_combat_system as gameplay_combat_system;
pub use engine_gameplay_crafting as gameplay_crafting;
pub use engine_gameplay_damage as gameplay_damage;
pub use engine_gameplay_dialogue as gameplay_dialogue;
pub use engine_gameplay_food as gameplay_food;
pub use engine_gameplay_health as gameplay_health;
pub use engine_gameplay_inventory as gameplay_inventory;
pub use engine_gameplay_item as gameplay_item;
pub use engine_gameplay_player_combat as gameplay_player_combat;
pub use engine_gameplay_replay as gameplay_replay;
pub use engine_gameplay_save as gameplay_save;
pub use engine_gameplay_spell as gameplay_spell;
pub use engine_gameplay_status as gameplay_status;
pub use engine_lighting_light_system as lighting_light_system;
pub use engine_math::ffi as math;
pub use engine_net as net;
pub use engine_net_anticheat as net_anticheat;
pub use engine_net_connection as net_connection;
pub use engine_net_content as net_content;
pub use engine_net_encryption as net_encryption;
pub use engine_net_lobby as net_lobby;
pub use engine_net_manager as net_manager;
pub use engine_net_perf as net_perf;
pub use engine_net_prediction as net_prediction;
pub use engine_net_protocol as net_protocol;
pub use engine_net_replication as net_replication;
pub use engine_net_rpc as net_rpc;
pub use engine_net_snapshots as net_snapshots;
pub use engine_net_socket as net_socket;
pub use engine_net_state_sync as net_state_sync;
pub use engine_net_tcp as net_tcp;
pub use engine_net_transport as net_transport;
pub use engine_net_udp as net_udp;
pub use engine_scripting_console as scripting_console;
pub use engine_scripting_visual as scripting_visual;
pub use engine_ui_atlas as ui_atlas;
pub use engine_ui_button as ui_button;
pub use engine_ui_checkbox as ui_checkbox;
pub use engine_ui_combobox as ui_combobox;
pub use engine_ui_context_menu as ui_context_menu;
pub use engine_ui_layout_solver as ui_layout_solver;
pub use engine_ui_modal_manager as ui_modal_manager;
pub use engine_ui_progressbar as ui_progressbar;
pub use engine_ui_radio_button as ui_radio_button;
pub use engine_ui_scroll_view as ui_scroll_view;
pub use engine_ui_slider as ui_slider;
pub use engine_ui_tab_widget as ui_tab_widget;
pub use engine_ui_text_field as ui_text_field;
