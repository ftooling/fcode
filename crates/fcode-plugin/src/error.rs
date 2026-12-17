// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Plugin runtime error types.

use thiserror::Error;

/// Errors raised during plugin manifest parsing, dependency resolution, or execution.
#[derive(Debug, Error)]
pub enum PluginError {
    /// Invalid or malformed `fcode-plugin.toml`.
    #[error("plugin manifest error: {0}")]
    Manifest(String),
    /// Plugin declared an extension point without its required capability.
    #[error("capability denied for plugin `{plugin}`: `{capability}` is required")]
    CapabilityDenied {
        /// Plugin identifier.
        plugin: String,
        /// Missing capability token.
        capability: String,
    },
    /// Cyclic `inject`/`provide` dependency graph.
    #[error("cyclic plugin dependency: {0}")]
    CyclicDependency(String),
    /// Unknown plugin or command.
    #[error("plugin resource not found: {0}")]
    NotFound(String),
    /// Process or hook execution failure.
    #[error("plugin execution error: {0}")]
    Execution(String),
    /// Filesystem I/O failure.
    #[error("plugin I/O error: {0}")]
    Io(#[from] std::io::Error),
}
