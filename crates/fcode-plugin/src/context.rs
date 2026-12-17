// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Service registry and effect-scope tracking for plugin execution.
//!
//! [`ServiceRegistry`] records which services are core-owned and which are
//! contributed by plugins, allowing a plugin's effects to be withdrawn
//! atomically. [`EffectScope`] records everything a single plugin touched so
//! the host can report or roll back its impact.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A single service entry in the registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceDescriptor {
    /// Stable service key, such as `tools` or `ui_schemas`.
    pub key: String,
    /// Owning plugin name, or `None` for a core-provided service.
    pub provider_plugin: Option<String>,
    /// Human-readable description of the service.
    pub description: String,
}

/// Registry of core and plugin-provided services.
#[derive(Debug, Default, Clone)]
pub struct ServiceRegistry {
    services: BTreeMap<String, ServiceDescriptor>,
}

impl ServiceRegistry {
    /// Builds a registry seeded with the built-in core services.
    pub fn with_core_services() -> Self {
        let mut registry = Self::default();
        for key in [
            "tools",
            "commands",
            "middlewares",
            "providers",
            "triggers",
            "ui_schemas",
            "mcp_bridges",
            "events",
        ] {
            registry.provide(ServiceDescriptor {
                key: key.to_string(),
                provider_plugin: None,
                description: format!("Core {key} service"),
            });
        }
        registry
    }

    /// Registers or replaces a service descriptor.
    pub fn provide(&mut self, desc: ServiceDescriptor) {
        self.services.insert(desc.key.clone(), desc);
    }

    /// Withdraws every service owned by `plugin`, returning their keys.
    pub fn withdraw_by_plugin(&mut self, plugin: &str) -> Vec<String> {
        let withdrawn: Vec<String> = self
            .services
            .iter()
            .filter(|(_, desc)| desc.provider_plugin.as_deref() == Some(plugin))
            .map(|(key, _)| key.clone())
            .collect();
        for key in &withdrawn {
            self.services.remove(key);
        }
        withdrawn
    }

    /// Returns `true` when a service with `key` is registered.
    pub fn has(&self, key: &str) -> bool {
        self.services.contains_key(key)
    }

    /// Returns the descriptor for `key`, if present.
    pub fn get(&self, key: &str) -> Option<&ServiceDescriptor> {
        self.services.get(key)
    }

    /// Returns all registered service keys in sorted order.
    pub fn keys(&self) -> Vec<String> {
        self.services.keys().cloned().collect()
    }
}

/// Records all effects produced by a single plugin during execution.
#[derive(Debug, Default, Clone)]
pub struct EffectScope {
    plugin: String,
    services: Vec<String>,
    tools: Vec<String>,
    commands: Vec<String>,
    middlewares: usize,
    triggers: Vec<String>,
    ui_schema: bool,
    mcp_bridges: Vec<String>,
}

impl EffectScope {
    /// Creates an empty scope attributed to `plugin`.
    pub fn new(plugin: impl Into<String>) -> Self {
        Self {
            plugin: plugin.into(),
            ..Self::default()
        }
    }

    /// Returns the plugin this scope belongs to.
    pub fn plugin(&self) -> &str {
        &self.plugin
    }

    /// Records a contributed service key.
    pub fn add_service(&mut self, key: impl Into<String>) {
        self.services.push(key.into());
    }

    /// Records a contributed tool name.
    pub fn add_tool(&mut self, name: impl Into<String>) {
        self.tools.push(name.into());
    }

    /// Records a contributed command name.
    pub fn add_command(&mut self, name: impl Into<String>) {
        self.commands.push(name.into());
    }

    /// Records a contributed middleware count.
    pub fn add_middlewares(&mut self, count: usize) {
        self.middlewares += count;
    }

    /// Records a contributed trigger name.
    pub fn add_trigger(&mut self, name: impl Into<String>) {
        self.triggers.push(name.into());
    }

    /// Marks that the plugin contributed a UI schema.
    pub fn set_ui_schema(&mut self, present: bool) {
        self.ui_schema = present;
    }

    /// Records a contributed MCP bridge name.
    pub fn add_mcp_bridge(&mut self, name: impl Into<String>) {
        self.mcp_bridges.push(name.into());
    }

    /// Clears all recorded effects while keeping the plugin identity.
    pub fn clear(&mut self) {
        self.services.clear();
        self.tools.clear();
        self.commands.clear();
        self.middlewares = 0;
        self.triggers.clear();
        self.ui_schema = false;
        self.mcp_bridges.clear();
    }

    /// Returns `true` when no effects have been recorded.
    pub fn is_empty(&self) -> bool {
        self.services.is_empty()
            && self.tools.is_empty()
            && self.commands.is_empty()
            && self.middlewares == 0
            && self.triggers.is_empty()
            && !self.ui_schema
            && self.mcp_bridges.is_empty()
    }

    /// Returns the number of recorded services.
    pub fn service_count(&self) -> usize {
        self.services.len()
    }

    /// Returns the number of recorded tools.
    pub fn tool_count(&self) -> usize {
        self.tools.len()
    }

    /// Returns the number of recorded commands.
    pub fn command_count(&self) -> usize {
        self.commands.len()
    }

    /// Returns the number of recorded middlewares.
    pub fn middleware_count(&self) -> usize {
        self.middlewares
    }

    /// Returns the number of recorded triggers.
    pub fn trigger_count(&self) -> usize {
        self.triggers.len()
    }

    /// Returns the number of recorded MCP bridges.
    pub fn mcp_bridge_count(&self) -> usize {
        self.mcp_bridges.len()
    }

    /// Returns `true` when a UI schema was recorded.
    pub fn has_ui_schema(&self) -> bool {
        self.ui_schema
    }

    /// Returns the total number of recorded extension effects.
    pub fn total(&self) -> usize {
        self.service_count()
            + self.tool_count()
            + self.command_count()
            + self.middleware_count()
            + self.trigger_count()
            + self.mcp_bridge_count()
            + usize::from(self.ui_schema)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_services_are_seeded() {
        let registry = ServiceRegistry::with_core_services();
        for key in [
            "tools",
            "commands",
            "middlewares",
            "providers",
            "triggers",
            "ui_schemas",
            "mcp_bridges",
            "events",
        ] {
            assert!(registry.has(key), "missing core service {key}");
            assert_eq!(registry.get(key).unwrap().provider_plugin, None);
        }
        assert_eq!(registry.keys().len(), 8);
    }

    #[test]
    fn provide_and_withdraw() {
        let mut registry = ServiceRegistry::with_core_services();
        registry.provide(ServiceDescriptor {
            key: "custom.a".to_string(),
            provider_plugin: Some("plugin-a".to_string()),
            description: "A custom service".to_string(),
        });
        registry.provide(ServiceDescriptor {
            key: "custom.b".to_string(),
            provider_plugin: Some("plugin-b".to_string()),
            description: "Another service".to_string(),
        });

        assert!(registry.has("custom.a"));
        assert_eq!(
            registry.get("custom.a").unwrap().description,
            "A custom service"
        );

        let mut withdrawn = registry.withdraw_by_plugin("plugin-a");
        withdrawn.sort();
        assert_eq!(withdrawn, vec!["custom.a"]);
        assert!(!registry.has("custom.a"));
        assert!(registry.has("custom.b"));
        assert_eq!(registry.keys().len(), 9);
    }

    #[test]
    fn effect_scope_tracks_and_clears() {
        let mut scope = EffectScope::new("plugin-a");
        assert!(scope.is_empty());
        assert_eq!(scope.plugin(), "plugin-a");

        scope.add_service("custom.a");
        scope.add_tool("tool.one");
        scope.add_command("cmd.one");
        scope.add_middlewares(2);
        scope.add_trigger("trigger.one");
        scope.set_ui_schema(true);
        scope.add_mcp_bridge("bridge.one");

        assert!(!scope.is_empty());
        assert_eq!(scope.service_count(), 1);
        assert_eq!(scope.tool_count(), 1);
        assert_eq!(scope.command_count(), 1);
        assert_eq!(scope.middleware_count(), 2);
        assert_eq!(scope.trigger_count(), 1);
        assert_eq!(scope.mcp_bridge_count(), 1);
        assert!(scope.has_ui_schema());
        assert_eq!(scope.total(), 8);

        scope.clear();
        assert!(scope.is_empty());
        assert_eq!(scope.plugin(), "plugin-a");
    }
}
