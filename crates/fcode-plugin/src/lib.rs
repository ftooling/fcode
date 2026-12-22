// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Cordis-inspired composable plugin runtime for `fcode`.

#![warn(missing_docs)]

pub mod context;
pub mod error;
pub mod manifest;
pub mod runtime;

pub use context::{EffectScope, ServiceDescriptor, ServiceRegistry};
pub use error::PluginError;
pub use manifest::{
    ALLOWED_CAPABILITIES, MAX_MANIFEST_BYTES, PluginCommand, PluginManifest, PluginMcpBridgeDef,
    PluginMiddlewareDef, PluginToolDef, PluginTriggerDef, parse_manifest, scaffold_plugin,
};
pub use runtime::{
    CordisRuntime, MiddlewareDecision, PluginLifecycleState, PluginRecordView, RuntimeSnapshot,
    run_declared_command,
};
