// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Cordis-inspired composable plugin runtime for `fcode`.

#![warn(missing_docs)]

pub mod context;
pub mod error;
pub mod manifest;
pub mod panel;
pub mod runtime;

pub use context::{EffectScope, ServiceDescriptor, ServiceRegistry};
pub use error::PluginError;
pub use manifest::{
    ALLOWED_CAPABILITIES, MAX_MANIFEST_BYTES, MAX_PANEL_ACTIONS, MAX_PLUGIN_COMMANDS,
    MAX_PLUGIN_MCP_BRIDGES, MAX_PLUGIN_MIDDLEWARES, MAX_PLUGIN_TOOLS, MAX_PLUGIN_TRIGGERS,
    MAX_SYSTEM_PROMPT_FILE_BYTES, MAX_VERTICAL_MODES, MAX_VERTICAL_PANELS,
    MAX_VERTICAL_PROMPT_BYTES, PluginCommand, PluginManifest, PluginMcpBridgeDef,
    PluginMiddlewareDef, PluginModeDef, PluginPanelActionDef, PluginToolDef, PluginTriggerDef,
    PluginUiPanelDef, PluginVerticalDef, parse_manifest, read_plugin_manifest,
    read_plugin_text_file, scaffold_plugin, valid_hex_color, validate_plugin_files,
    validate_relative_plugin_path,
};
pub use panel::{
    MAX_PANEL_ENTRIES, MAX_PANEL_JSON_BYTES, MAX_PANEL_STRING_CHARS, MAX_TABLE_COLUMNS,
    validate_panel_payload,
};
pub use runtime::{
    CordisRuntime, MiddlewareDecision, PluginLifecycleState, PluginRecordView, RuntimeSnapshot,
    VerticalPackView, run_declared_command,
};
