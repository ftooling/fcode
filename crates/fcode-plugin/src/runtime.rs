// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Plugin runtime: dependency-aware lifecycle management, effect tracking,
//! middleware evaluation and safe command execution.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::context::{EffectScope, ServiceDescriptor, ServiceRegistry};
use crate::error::PluginError;
use crate::hooks::{HookDispatchReport, LifecycleHookTarget, run_lifecycle_hooks};
use crate::manifest::{
    MAX_SYSTEM_PROMPT_FILE_BYTES, PluginCommand, PluginHookDef, PluginManifest, PluginMcpBridgeDef,
    PluginModeDef, PluginSettingDef, PluginStatusPillDef, PluginToolDef, PluginTriggerDef,
    PluginUiPanelDef, PluginVerticalDef, read_plugin_text_file,
};

/// The lifecycle state of a plugin inside the runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum PluginLifecycleState {
    /// The manifest has been registered but not yet started.
    Registered,
    /// The plugin is waiting for one or more injected services.
    PendingDeps(Vec<String>),
    /// The plugin is in the process of registering its effects.
    Starting,
    /// The plugin is active and all of its effects are registered.
    Ready,
    /// The plugin is being torn down.
    Disposing,
    /// The plugin has been torn down and all effects are withdrawn.
    Disposed,
    /// The plugin failed to start or to reload.
    Failed(String),
}

/// The decision produced by a `pre_tool` middleware hook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum MiddlewareDecision {
    /// The tool invocation is allowed to proceed.
    Allow,
    /// The tool invocation is blocked by a plugin.
    Deny {
        /// The plugin that denied the invocation.
        plugin: String,
        /// The human readable reason for the denial.
        reason: String,
    },
    /// The tool invocation is allowed with an additional annotation.
    Annotate {
        /// The plugin that annotated the invocation.
        plugin: String,
        /// The annotation note attached by the plugin.
        note: String,
    },
}

/// A serialized, read-only view of a registered plugin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginRecordView {
    /// Unique plugin name.
    pub name: String,
    /// Plugin version string.
    pub version: String,
    /// Human readable plugin description.
    pub description: String,
    /// The scope the plugin was registered under.
    pub scope: String,
    /// Filesystem path the plugin was loaded from.
    pub path: String,
    /// Whether the plugin is enabled.
    pub enabled: bool,
    /// Declared capability names.
    pub capabilities: Vec<String>,
    /// Service keys the plugin injects.
    pub inject: Vec<String>,
    /// Service keys the plugin provides.
    pub provide: Vec<String>,
    /// Current lifecycle state.
    pub lifecycle: PluginLifecycleState,
    /// Names of the currently active commands.
    pub commands: Vec<String>,
    /// Names of the currently active tools.
    pub tools: Vec<String>,
    /// Number of currently active middlewares.
    pub middlewares: usize,
    /// Names of the currently active triggers.
    pub triggers: Vec<String>,
    /// Whether an active UI schema is registered.
    pub has_ui_schema: bool,
    /// Names of the currently active MCP bridges.
    pub mcp_bridges: Vec<String>,
    /// Whether an active vertical declaration is present.
    #[serde(default)]
    pub has_vertical: bool,
    /// Active vertical mode identifiers.
    #[serde(default)]
    pub modes: Vec<String>,
    /// Active declarative panel identifiers.
    #[serde(default)]
    pub panels: Vec<String>,
    /// Active lifecycle hook names.
    #[serde(default)]
    pub hooks: Vec<String>,
}

/// Serialized view of one active vertical workbench pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerticalPackView {
    /// Owning plugin name.
    pub plugin: String,
    /// Plugin scope (`builtin`, `workspace`, `user`).
    pub scope: String,
    /// Stable vertical identifier.
    pub id: String,
    /// Human-readable name.
    pub display_name: String,
    /// Optional playful name.
    pub playful_name: Option<String>,
    /// Optional tagline.
    pub tagline: Option<String>,
    /// Validated `#RRGGBB` accent color.
    pub accent_hex: String,
    /// Optional dark-surface ink color.
    pub accent_ink_dark: Option<String>,
    /// Optional light-surface ink color.
    pub accent_ink_light: Option<String>,
    /// Default mode id.
    pub default_mode: Option<String>,
    /// Validated prompt text loaded from `system_prompt_file`.
    pub system_prompt: String,
    /// Declared capabilities of the owning plugin.
    pub capabilities: Vec<String>,
    /// Declared slash-command modes.
    pub modes: Vec<PluginModeDef>,
    /// Declared declarative UI panels.
    pub panels: Vec<PluginUiPanelDef>,
    /// Declared statusline/header pill indicators.
    #[serde(default)]
    pub status_pills: Vec<PluginStatusPillDef>,
    /// Declared pack-scoped settings entries.
    #[serde(default)]
    pub settings: Vec<PluginSettingDef>,
    /// MCP bridges declared by the owning plugin.
    pub mcp_bridges: Vec<PluginMcpBridgeDef>,
}

/// A point-in-time snapshot of the whole runtime.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeSnapshot {
    /// All service keys currently present in the registry.
    pub services: Vec<String>,
    /// Views of every registered plugin.
    pub plugins: Vec<PluginRecordView>,
    /// Number of plugins in the `Ready` state.
    pub ready_count: usize,
    /// Number of plugins in the `PendingDeps` state.
    pub pending_count: usize,
}

/// Mutable state kept for a registered plugin.
struct PluginRecord {
    manifest: PluginManifest,
    root_path: PathBuf,
    scope: String,
    enabled: bool,
    lifecycle: PluginLifecycleState,
    effects: EffectScope,
}

impl PluginRecord {
    fn new(manifest: PluginManifest, root_path: PathBuf, scope: String, enabled: bool) -> Self {
        let effects = EffectScope::new(manifest.name.clone());
        let lifecycle = if enabled {
            PluginLifecycleState::Registered
        } else {
            PluginLifecycleState::Disposed
        };
        Self {
            manifest,
            root_path,
            scope,
            enabled,
            lifecycle,
            effects,
        }
    }
}

/// The Cordis-style plugin runtime.
pub struct CordisRuntime {
    services: ServiceRegistry,
    plugins: Vec<PluginRecord>,
}

impl std::fmt::Debug for CordisRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CordisRuntime")
            .field("plugin_count", &self.plugins.len())
            .finish_non_exhaustive()
    }
}

impl Default for CordisRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl CordisRuntime {
    /// Creates an empty runtime seeded with the core services.
    pub fn new() -> Self {
        Self {
            services: ServiceRegistry::with_core_services(),
            plugins: Vec::new(),
        }
    }

    /// Returns the index of the plugin with the given name, if registered.
    fn index_of(&self, name: &str) -> Option<usize> {
        self.plugins.iter().position(|p| p.manifest.name == name)
    }

    /// Returns the manifest currently registered for `name`, if present.
    #[must_use]
    pub fn registered_manifest(&self, name: &str) -> Option<&PluginManifest> {
        self.index_of(name)
            .map(|index| &self.plugins[index].manifest)
    }

    /// Registers a manifest. Re-registering a name replaces the old record and
    /// withdraws any services previously provided by it.
    pub fn register(
        &mut self,
        manifest: PluginManifest,
        root_path: PathBuf,
        scope: impl Into<String>,
        enabled: bool,
    ) {
        let name = manifest.name.clone();
        if let Some(index) = self.index_of(&name) {
            self.plugins[index].effects.clear();
            self.services.withdraw_by_plugin(&name);
            self.plugins.remove(index);
        }
        self.plugins.push(PluginRecord::new(
            manifest,
            root_path,
            scope.into(),
            enabled,
        ));
    }

    /// Starts every enabled plugin in dependency (topological) order.
    ///
    /// A plugin becomes `Ready` only once all of its injected service keys are
    /// present in the registry. Plugins with unmet dependencies are placed in
    /// `PendingDeps`. A dependency cycle among enabled plugins is rejected with
    /// [`PluginError::CyclicDependency`].
    pub fn start_all(&mut self) -> Result<(), PluginError> {
        let enabled: Vec<usize> = self
            .plugins
            .iter()
            .enumerate()
            .filter(|(_, p)| p.enabled)
            .map(|(i, _)| i)
            .collect();

        self.detect_cycles(&enabled)?;

        let mut started: HashSet<String> = HashSet::new();
        loop {
            let mut progressed = false;
            for &index in &enabled {
                let name = self.plugins[index].manifest.name.clone();
                if started.contains(&name) {
                    continue;
                }
                if self.plugins[index].lifecycle == PluginLifecycleState::Ready {
                    started.insert(name);
                    continue;
                }

                let missing = self.missing_inject(index);
                if missing.is_empty() {
                    self.activate(index);
                    started.insert(name);
                    progressed = true;
                } else {
                    self.plugins[index].lifecycle = PluginLifecycleState::PendingDeps(missing);
                    self.plugins[index].effects.clear();
                }
            }
            if !progressed {
                break;
            }
        }
        Ok(())
    }

    /// Detects cycles formed by `inject`/`provide` edges among enabled plugins.
    fn detect_cycles(&self, enabled: &[usize]) -> Result<(), PluginError> {
        self.detect_cycles_with_override(enabled, None)
    }

    /// Detects cycles among `enabled`, optionally treating `replacement` as
    /// the manifest of one plugin without mutating the runtime first.
    fn detect_cycles_with_override(
        &self,
        enabled: &[usize],
        replacement: Option<(usize, &PluginManifest)>,
    ) -> Result<(), PluginError> {
        let manifest_at = |index: usize| match replacement {
            Some((replaced, manifest)) if replaced == index => manifest,
            _ => &self.plugins[index].manifest,
        };
        let mut provider_of: HashMap<String, String> = HashMap::new();
        for &index in enabled {
            let record = manifest_at(index);
            for key in &record.provide {
                provider_of
                    .entry(key.clone())
                    .or_insert_with(|| record.name.clone());
            }
        }

        let mut local: HashMap<String, usize> = HashMap::new();
        for (position, &index) in enabled.iter().enumerate() {
            local.insert(manifest_at(index).name.clone(), position);
        }

        let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); enabled.len()];
        for (position, &index) in enabled.iter().enumerate() {
            for key in &manifest_at(index).inject {
                if let Some(provider) = provider_of.get(key)
                    && let Some(&provider_position) = local.get(provider)
                    && provider_position != position
                {
                    adjacency[provider_position].push(position);
                }
            }
        }

        let mut color = vec![0u8; enabled.len()];
        let mut stack: Vec<usize> = Vec::new();
        for position in 0..enabled.len() {
            if color[position] != 0 {
                continue;
            }
            if let Some(cycle) = dfs_cycle(&adjacency, &mut color, &mut stack, position) {
                let names: Vec<String> = cycle
                    .iter()
                    .filter_map(|&p| enabled.get(p))
                    .map(|&i| manifest_at(i).name.clone())
                    .collect();
                return Err(PluginError::CyclicDependency(format!(
                    "cyclic plugin dependency detected: {}",
                    names.join(" -> ")
                )));
            }
        }
        Ok(())
    }

    /// Returns the injected keys that are not currently satisfied for a plugin.
    fn missing_inject(&self, index: usize) -> Vec<String> {
        self.plugins[index]
            .manifest
            .inject
            .iter()
            .filter(|key| !self.services.has(key.as_str()))
            .cloned()
            .collect()
    }

    /// Registers every effect declared by a plugin and marks it `Ready`.
    fn activate(&mut self, index: usize) {
        let name = self.plugins[index].manifest.name.clone();
        let (
            provide,
            tool_names,
            command_names,
            middleware_count,
            trigger_names,
            ui_schema,
            mcp_names,
        ) = {
            let record = &self.plugins[index];
            (
                record.manifest.provide.clone(),
                record
                    .manifest
                    .tools
                    .iter()
                    .map(|t| t.name.clone())
                    .collect::<Vec<_>>(),
                record
                    .manifest
                    .commands
                    .iter()
                    .map(|c| c.name.clone())
                    .collect::<Vec<_>>(),
                record.manifest.middlewares.len(),
                record
                    .manifest
                    .triggers
                    .iter()
                    .map(|t| t.name.clone())
                    .collect::<Vec<_>>(),
                record.manifest.ui_schema.is_some(),
                record
                    .manifest
                    .mcp_bridges
                    .iter()
                    .map(|b| b.name.clone())
                    .collect::<Vec<_>>(),
            )
        };

        self.plugins[index].lifecycle = PluginLifecycleState::Starting;
        self.plugins[index].effects.clear();
        self.services.withdraw_by_plugin(&name);

        for key in provide {
            let descriptor = ServiceDescriptor {
                key: key.clone(),
                provider_plugin: Some(name.clone()),
                description: format!("Service provided by plugin `{name}`"),
            };
            self.services.provide(descriptor);
            self.plugins[index].effects.add_service(key.clone());
        }
        for tool in tool_names {
            self.plugins[index].effects.add_tool(tool);
        }
        for command in command_names {
            self.plugins[index].effects.add_command(command);
        }
        self.plugins[index]
            .effects
            .add_middlewares(middleware_count);
        for trigger in trigger_names {
            self.plugins[index].effects.add_trigger(trigger);
        }
        if ui_schema {
            self.plugins[index].effects.set_ui_schema(true);
        }
        for bridge in mcp_names {
            self.plugins[index].effects.add_mcp_bridge(bridge);
        }

        self.plugins[index].lifecycle = PluginLifecycleState::Ready;
    }

    /// Withdraws all effects of a plugin and cascades unmet dependencies.
    fn teardown(&mut self, name: &str, disabled: bool) -> Result<(), PluginError> {
        let index = self
            .index_of(name)
            .ok_or_else(|| PluginError::NotFound(name.to_string()))?;

        self.plugins[index].lifecycle = PluginLifecycleState::Disposing;
        self.plugins[index].effects.clear();
        self.services.withdraw_by_plugin(name);
        self.plugins[index].lifecycle = PluginLifecycleState::Disposed;
        if disabled {
            self.plugins[index].enabled = false;
        }
        self.reconcile();
        Ok(())
    }

    /// Moves any `Ready` plugin whose dependencies became unmet back into
    /// `PendingDeps`, unwinding its effects. Repeats until stable.
    fn reconcile(&mut self) {
        loop {
            let mut changed = false;
            for index in 0..self.plugins.len() {
                if !self.plugins[index].enabled
                    || self.plugins[index].lifecycle != PluginLifecycleState::Ready
                {
                    continue;
                }
                let missing = self.missing_inject(index);
                if !missing.is_empty() {
                    let name = self.plugins[index].manifest.name.clone();
                    self.plugins[index].lifecycle = PluginLifecycleState::Disposing;
                    self.plugins[index].effects.clear();
                    self.services.withdraw_by_plugin(&name);
                    self.plugins[index].lifecycle = PluginLifecycleState::PendingDeps(missing);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Disables a plugin, withdrawing all of its effects and cascading to
    /// dependents whose injected services are no longer available.
    pub fn disable(&mut self, name: &str) -> Result<(), PluginError> {
        self.teardown(name, true)
    }

    /// Unloads a plugin completely, withdrawing its effects, cascading to
    /// dependents, and removing its runtime record.
    pub fn unload(&mut self, name: &str) -> Result<(), PluginError> {
        self.teardown(name, true)?;
        if let Some(index) = self.index_of(name) {
            self.plugins.remove(index);
        }
        Ok(())
    }

    /// Resolves the index and validates enabling `name` without mutating.
    fn preflight_enable(&self, name: &str) -> Result<usize, PluginError> {
        let index = self
            .index_of(name)
            .ok_or_else(|| PluginError::NotFound(name.to_string()))?;
        let candidate_enabled: Vec<usize> = self
            .plugins
            .iter()
            .enumerate()
            .filter(|(position, plugin)| plugin.enabled || *position == index)
            .map(|(position, _)| position)
            .collect();
        self.detect_cycles(&candidate_enabled)?;
        Ok(index)
    }

    /// Checks whether [`Self::enable`] would accept the transition without
    /// mutating the runtime.
    pub fn check_enable(&self, name: &str) -> Result<(), PluginError> {
        self.preflight_enable(name).map(|_| ())
    }

    /// Enables a previously disabled plugin and re-runs the start sequence.
    ///
    /// A transition rejected by dependency cycle detection leaves the runtime
    /// exactly as it was.
    pub fn enable(&mut self, name: &str) -> Result<(), PluginError> {
        let index = self.preflight_enable(name)?;
        self.plugins[index].enabled = true;
        self.plugins[index].lifecycle = PluginLifecycleState::Registered;
        self.start_all()
    }

    /// Replaces a plugin's manifest, cleanly unwinding the old effects first.
    ///
    /// A plugin that was off stays off; reloading never starts a disabled
    /// plugin.
    pub fn reload(&mut self, name: &str, manifest: PluginManifest) -> Result<(), PluginError> {
        let index = self
            .index_of(name)
            .ok_or_else(|| PluginError::NotFound(name.to_string()))?;
        let enabled = self.plugins[index].enabled;
        if enabled {
            let enabled_indices: Vec<usize> = self
                .plugins
                .iter()
                .enumerate()
                .filter(|(_, plugin)| plugin.enabled)
                .map(|(index, _)| index)
                .collect();
            self.detect_cycles_with_override(&enabled_indices, Some((index, &manifest)))?;
        }

        self.plugins[index].lifecycle = PluginLifecycleState::Disposing;
        self.plugins[index].effects.clear();
        self.services.withdraw_by_plugin(name);
        self.plugins[index].manifest = manifest;
        self.plugins[index].lifecycle = if enabled {
            PluginLifecycleState::Registered
        } else {
            PluginLifecycleState::Disposed
        };
        if enabled {
            self.reconcile();
            self.start_all()?;
        }
        Ok(())
    }

    /// Returns all active lifecycle hooks paired with their owning plugin and
    /// capabilities, sorted deterministically by plugin name then hook name.
    #[must_use]
    pub fn lifecycle_hook_targets(&self, event: &str) -> Vec<LifecycleHookTarget> {
        let mut targets = Vec::new();
        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            for hook in &record.manifest.hooks {
                if hook.event == event {
                    targets.push(LifecycleHookTarget {
                        plugin: record.manifest.name.clone(),
                        hook: hook.clone(),
                        capabilities: record.manifest.capabilities.clone(),
                    });
                }
            }
        }
        targets.sort_by(|left, right| {
            left.plugin
                .cmp(&right.plugin)
                .then_with(|| left.hook.name.cmp(&right.hook.name))
        });
        targets
    }

    /// Returns all active lifecycle hooks sorted by plugin name then hook name.
    #[must_use]
    pub fn registered_hooks(&self) -> Vec<(String, PluginHookDef)> {
        let mut hooks: Vec<(String, PluginHookDef)> = self
            .plugins
            .iter()
            .filter(|record| record.lifecycle == PluginLifecycleState::Ready)
            .flat_map(|record| {
                record
                    .manifest
                    .hooks
                    .iter()
                    .map(|hook| (record.manifest.name.clone(), hook.clone()))
            })
            .collect();
        hooks.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.name.cmp(&right.1.name))
        });
        hooks
    }

    /// Dispatches one lifecycle event to every active hook in deterministic
    /// order.
    ///
    /// Hook failures are captured in the returned report and never crash the
    /// caller. Only `block` hooks on `before_compaction` can deny the lifecycle
    /// point; hooks never widen permissions.
    #[must_use]
    pub fn dispatch_lifecycle_hooks(
        &self,
        event: &str,
        payload: &serde_json::Value,
        workspace: &Path,
    ) -> HookDispatchReport {
        let targets = self.lifecycle_hook_targets(event);
        run_lifecycle_hooks(&targets, event, payload, workspace)
    }

    /// Evaluates all active `pre_tool` middlewares for a tool invocation.
    ///
    /// The first matching `deny` wins; otherwise the first matching `annotate`
    /// is returned; otherwise the invocation is allowed.
    pub fn evaluate_pre_tool(&self, tool_name: &str, args_json: &str) -> MiddlewareDecision {
        let mut annotation: Option<(String, String)> = None;

        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            let plugin = record.manifest.name.clone();
            for middleware in &record.manifest.middlewares {
                if middleware.hook != "pre_tool" {
                    continue;
                }
                if !tool_pattern_matches(&middleware.tool_pattern, tool_name) {
                    continue;
                }
                if let Some(needle) = &middleware.arg_contains
                    && !args_json.contains(needle.as_str())
                {
                    continue;
                }
                match middleware.action.as_str() {
                    "deny" => {
                        return MiddlewareDecision::Deny {
                            plugin,
                            reason: middleware.message.clone(),
                        };
                    }
                    "annotate" if annotation.is_none() => {
                        annotation = Some((plugin.clone(), middleware.message.clone()));
                    }
                    _ => {}
                }
            }
        }

        match annotation {
            Some((plugin, note)) => MiddlewareDecision::Annotate { plugin, note },
            None => MiddlewareDecision::Allow,
        }
    }

    /// Evaluates all active `post_tool` middlewares for a completed tool call.
    ///
    /// The first matching `deny` wins; otherwise the first matching `annotate`
    /// is returned; otherwise the output is allowed unchanged.
    pub fn evaluate_post_tool(
        &self,
        tool_name: &str,
        args_json: &str,
        output: &str,
    ) -> MiddlewareDecision {
        let mut annotation: Option<(String, String)> = None;
        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            let plugin = record.manifest.name.clone();
            for middleware in &record.manifest.middlewares {
                if middleware.hook != "post_tool" {
                    continue;
                }
                if !tool_pattern_matches(&middleware.tool_pattern, tool_name) {
                    continue;
                }
                if let Some(needle) = &middleware.arg_contains
                    && !args_json.contains(needle.as_str())
                    && !output.contains(needle.as_str())
                {
                    continue;
                }
                match middleware.action.as_str() {
                    "deny" => {
                        return MiddlewareDecision::Deny {
                            plugin,
                            reason: middleware.message.clone(),
                        };
                    }
                    "annotate" if annotation.is_none() => {
                        annotation = Some((plugin.clone(), middleware.message.clone()));
                    }
                    _ => {}
                }
            }
        }
        match annotation {
            Some((plugin, note)) => MiddlewareDecision::Annotate { plugin, note },
            None => MiddlewareDecision::Allow,
        }
    }

    /// Returns all currently active tools keyed by their tool name.
    pub fn registered_tools(&self) -> Vec<(String, PluginToolDef)> {
        let mut result = Vec::new();
        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            for tool in &record.manifest.tools {
                result.push((tool.name.clone(), tool.clone()));
            }
        }
        result
    }

    /// Returns all currently active commands keyed by their command name.
    pub fn registered_commands(&self) -> Vec<(String, PluginCommand)> {
        let mut result = Vec::new();
        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            for command in &record.manifest.commands {
                result.push((command.name.clone(), command.clone()));
            }
        }
        result
    }

    /// Returns declared command names for one ready plugin.
    #[must_use]
    pub fn declared_command_names_for_plugin(&self, plugin_name: &str) -> Vec<String> {
        self.plugins
            .iter()
            .find(|record| {
                record.manifest.name == plugin_name
                    && record.lifecycle == PluginLifecycleState::Ready
            })
            .map(|record| {
                record
                    .manifest
                    .commands
                    .iter()
                    .map(|command| command.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Returns all active commands paired with their owning plugin name.
    pub fn registered_commands_detailed(&self) -> Vec<(String, PluginCommand)> {
        let mut result = Vec::new();
        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            for command in &record.manifest.commands {
                result.push((record.manifest.name.clone(), command.clone()));
            }
        }
        result
    }

    /// Resolve one slash command by name with or without a leading slash.
    ///
    /// Returns the owning plugin name and the declared command.
    #[must_use]
    pub fn find_command(&self, command: &str) -> Option<(String, PluginCommand)> {
        let needle = command.trim().trim_start_matches('/').to_ascii_lowercase();
        if needle.is_empty() {
            return None;
        }
        self.registered_commands_detailed()
            .into_iter()
            .find(|(_, def)| {
                def.name
                    .trim()
                    .trim_start_matches('/')
                    .eq_ignore_ascii_case(&needle)
            })
    }

    /// Returns all currently active UI schemas keyed by tool name.
    pub fn registered_ui_schemas(&self) -> Vec<(String, serde_json::Value)> {
        let mut result = Vec::new();
        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            if let Some(schema) = &record.manifest.ui_schema {
                result.push((record.manifest.name.clone(), schema.clone()));
            }
        }
        result
    }

    /// Returns all currently active triggers keyed by their trigger name.
    pub fn registered_triggers(&self) -> Vec<(String, PluginTriggerDef)> {
        let mut result = Vec::new();
        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            for trigger in &record.manifest.triggers {
                result.push((trigger.name.clone(), trigger.clone()));
            }
        }
        result
    }

    /// Returns all currently active MCP bridges keyed by their bridge name.
    pub fn registered_mcp_bridges(&self) -> Vec<(String, PluginMcpBridgeDef)> {
        let mut result = Vec::new();
        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            for bridge in &record.manifest.mcp_bridges {
                result.push((bridge.name.clone(), bridge.clone()));
            }
        }
        result
    }

    /// Returns a reference to the shared service registry.
    pub fn service_registry(&self) -> &ServiceRegistry {
        &self.services
    }

    /// Builds a point-in-time snapshot of the runtime.
    pub fn snapshot(&self) -> RuntimeSnapshot {
        let plugins: Vec<PluginRecordView> = self
            .plugins
            .iter()
            .map(|record| self.record_view(record))
            .collect();
        let ready_count = self
            .plugins
            .iter()
            .filter(|p| p.lifecycle == PluginLifecycleState::Ready)
            .count();
        let pending_count = self
            .plugins
            .iter()
            .filter(|p| matches!(p.lifecycle, PluginLifecycleState::PendingDeps(_)))
            .count();
        let services = self.services.keys();

        RuntimeSnapshot {
            services,
            plugins,
            ready_count,
            pending_count,
        }
    }

    /// Creates the read-only view of a single plugin record.
    fn record_view(&self, record: &PluginRecord) -> PluginRecordView {
        let active = record.lifecycle == PluginLifecycleState::Ready;
        let empty = Vec::new();

        PluginRecordView {
            name: record.manifest.name.clone(),
            version: record.manifest.version.clone(),
            description: record.manifest.description.clone(),
            scope: record.scope.clone(),
            path: record.root_path.to_string_lossy().into_owned(),
            enabled: record.enabled,
            capabilities: record.manifest.capabilities.clone(),
            inject: record.manifest.inject.clone(),
            provide: record.manifest.provide.clone(),
            lifecycle: record.lifecycle.clone(),
            commands: if active {
                record
                    .manifest
                    .commands
                    .iter()
                    .map(|c| c.name.clone())
                    .collect()
            } else {
                empty.clone()
            },
            tools: if active {
                record
                    .manifest
                    .tools
                    .iter()
                    .map(|t| t.name.clone())
                    .collect()
            } else {
                empty.clone()
            },
            middlewares: if active {
                record.manifest.middlewares.len()
            } else {
                0
            },
            triggers: if active {
                record
                    .manifest
                    .triggers
                    .iter()
                    .map(|t| t.name.clone())
                    .collect()
            } else {
                empty.clone()
            },
            has_ui_schema: active && record.manifest.ui_schema.is_some(),
            mcp_bridges: if active {
                record
                    .manifest
                    .mcp_bridges
                    .iter()
                    .map(|b| b.name.clone())
                    .collect()
            } else {
                empty.clone()
            },
            has_vertical: active && record.manifest.vertical.is_some(),
            modes: if active {
                record
                    .manifest
                    .modes
                    .iter()
                    .map(|mode| mode.id.clone())
                    .collect()
            } else {
                empty.clone()
            },
            panels: if active {
                record
                    .manifest
                    .ui_panels
                    .iter()
                    .map(|panel| panel.id.clone())
                    .collect()
            } else {
                empty.clone()
            },
            hooks: if active {
                record
                    .manifest
                    .hooks
                    .iter()
                    .map(|hook| hook.name.clone())
                    .collect()
            } else {
                empty
            },
        }
    }

    /// Returns all active vertical packs with validated metadata, modes and
    /// declarative panels.
    pub fn vertical_packs(&self) -> Vec<VerticalPackView> {
        let mut packs = Vec::new();
        for record in &self.plugins {
            if record.lifecycle != PluginLifecycleState::Ready {
                continue;
            }
            let Some(vertical) = &record.manifest.vertical else {
                continue;
            };
            let system_prompt = vertical
                .system_prompt_file
                .as_deref()
                .and_then(|file| {
                    read_plugin_text_file(&record.root_path, file, MAX_SYSTEM_PROMPT_FILE_BYTES)
                        .ok()
                })
                .unwrap_or_default();
            packs.push(VerticalPackView {
                plugin: record.manifest.name.clone(),
                scope: record.scope.clone(),
                id: vertical.id.clone(),
                display_name: vertical.display_name.clone(),
                playful_name: vertical.playful_name.clone(),
                tagline: vertical.tagline.clone(),
                accent_hex: vertical.accent_hex.clone(),
                accent_ink_dark: vertical.accent_ink_dark.clone(),
                accent_ink_light: vertical.accent_ink_light.clone(),
                default_mode: vertical.default_mode.clone(),
                system_prompt,
                capabilities: record.manifest.capabilities.clone(),
                modes: record.manifest.modes.clone(),
                panels: record.manifest.ui_panels.clone(),
                status_pills: record.manifest.status_pills.clone(),
                settings: record.manifest.settings.clone(),
                mcp_bridges: record.manifest.mcp_bridges.clone(),
            });
        }
        packs
    }

    /// Finds an active vertical pack by vertical id or plugin name.
    #[must_use]
    pub fn find_vertical(&self, id_or_plugin: &str) -> Option<VerticalPackView> {
        self.vertical_packs()
            .into_iter()
            .find(|pack| pack.id == id_or_plugin || pack.plugin == id_or_plugin)
    }

    /// Finds an active mode by id or slash command within a vertical pack.
    #[must_use]
    pub fn find_vertical_mode(
        &self,
        id_or_plugin: &str,
        mode_or_command: &str,
    ) -> Option<(VerticalPackView, PluginModeDef)> {
        let pack = self.find_vertical(id_or_plugin)?;
        let needle = mode_or_command.trim().trim_start_matches('/');
        let mode = pack
            .modes
            .iter()
            .find(|mode| {
                mode.id.eq_ignore_ascii_case(needle)
                    || mode
                        .slash_command
                        .trim_start_matches('/')
                        .eq_ignore_ascii_case(needle)
            })
            .cloned()?;
        Some((pack, mode))
    }

    /// Finds an active vertical mode by its slash command across all packs.
    #[must_use]
    pub fn find_mode_by_slash_command(
        &self,
        slash_command: &str,
    ) -> Option<(VerticalPackView, PluginModeDef)> {
        let needle = slash_command.trim();
        let needle = if needle.starts_with('/') {
            needle.to_string()
        } else {
            format!("/{needle}")
        };
        for pack in self.vertical_packs() {
            let found = pack
                .modes
                .iter()
                .find(|mode| mode.slash_command.eq_ignore_ascii_case(&needle))
                .cloned();
            if let Some(mode) = found {
                return Some((pack, mode));
            }
        }
        None
    }

    /// Returns the shared vertical definition for a plugin when active.
    pub fn vertical_def(&self, plugin_name: &str) -> Option<PluginVerticalDef> {
        self.plugins
            .iter()
            .find(|record| {
                record.manifest.name == plugin_name
                    && record.lifecycle == PluginLifecycleState::Ready
            })
            .and_then(|record| record.manifest.vertical.clone())
    }

    /// Executes a declared command of a `Ready`, `process`-capable plugin.
    ///
    /// The executable must be a bare name (no path separators). The child
    /// process runs in `workspace` with a cleared environment plus a safe
    /// `PATH` and `HOME`, the manifest arguments and the supplied extra args.
    pub fn declared_command(
        &self,
        plugin_name: &str,
        command_name: &str,
    ) -> Result<PluginCommand, PluginError> {
        let record = self
            .plugins
            .iter()
            .find(|p| p.manifest.name == plugin_name)
            .ok_or_else(|| PluginError::NotFound(plugin_name.to_string()))?;

        if record.lifecycle != PluginLifecycleState::Ready {
            return Err(PluginError::Execution(format!(
                "plugin '{}' is not ready",
                plugin_name
            )));
        }
        if !record
            .manifest
            .capabilities
            .iter()
            .any(|capability| capability == "process")
        {
            return Err(PluginError::CapabilityDenied {
                plugin: plugin_name.to_string(),
                capability: "process".to_string(),
            });
        }

        record
            .manifest
            .commands
            .iter()
            .find(|c| c.name == command_name)
            .cloned()
            .ok_or_else(|| {
                PluginError::NotFound(format!(
                    "command '{}' not declared by plugin '{}'",
                    command_name, plugin_name
                ))
            })
    }

    /// Executes a declared command of a `Ready`, `process`-capable plugin.
    ///
    /// # Errors
    ///
    /// Returns a not-found, readiness, capability, execution, or I/O error.
    pub fn execute_command(
        &self,
        plugin_name: &str,
        command_name: &str,
        workspace: &Path,
        extra_args: &[String],
    ) -> Result<String, PluginError> {
        let command = self.declared_command(plugin_name, command_name)?;
        run_declared_command(&command, workspace, extra_args)
    }
}

/// Execute one already-validated plugin command declaration.
///
/// # Errors
///
/// Returns an execution or I/O error when the command cannot be started or
/// exits unsuccessfully.
pub fn run_declared_command(
    command: &PluginCommand,
    workspace: &Path,
    extra_args: &[String],
) -> Result<String, PluginError> {
    let executable = &command.executable;
    if executable.is_empty()
        || executable.contains('/')
        || executable.contains('\\')
        || executable == "."
        || executable == ".."
    {
        return Err(PluginError::Execution(format!(
            "invalid bare executable name '{}'",
            executable
        )));
    }

    let mut child = std::process::Command::new(executable);
    child
        .current_dir(workspace)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(path) = std::env::var_os("PATH") {
        child.env("PATH", path);
    }
    if let Some(home) = std::env::var_os("HOME") {
        child.env("HOME", home);
    }
    child.args(&command.args).args(extra_args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        child.process_group(0);
    }

    let mut child = child.spawn().map_err(PluginError::Io)?;
    #[cfg(windows)]
    let job = {
        use std::os::windows::io::AsRawHandle as _;
        let job = fcode_winjob::JobObject::create().map_err(PluginError::Io)?;
        job.assign(child.as_raw_handle()).map_err(PluginError::Io)?;
        Some(job)
    };
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| PluginError::Execution("plugin command stdout unavailable".to_string()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| PluginError::Execution("plugin command stderr unavailable".to_string()))?;
    let stdout_reader = std::thread::spawn(move || drain_capped(stdout, SYNC_COMMAND_OUTPUT_CAP));
    let stderr_reader = std::thread::spawn(move || drain_capped(stderr, SYNC_COMMAND_OUTPUT_CAP));
    let deadline = std::time::Instant::now() + SYNC_COMMAND_TIMEOUT;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait().map_err(PluginError::Io)? {
            Some(status) => break status,
            None if std::time::Instant::now() >= deadline => {
                timed_out = true;
                #[cfg(unix)]
                {
                    let pid = child.id();
                    let _ = fcode_winjob::kill_process_group(pid);
                }
                #[cfg(windows)]
                if let Some(job) = &job {
                    let _ = job.terminate();
                }
                let _ = child.kill();
                break child.wait().map_err(PluginError::Io)?;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    #[cfg(windows)]
    drop(job);
    let (stdout, stdout_exceeded) = stdout_reader
        .join()
        .map_err(|_| PluginError::Execution("plugin stdout reader panicked".to_string()))?;
    let (stderr, stderr_exceeded) = stderr_reader
        .join()
        .map_err(|_| PluginError::Execution("plugin stderr reader panicked".to_string()))?;
    if timed_out {
        return Err(PluginError::Execution(format!(
            "command '{}' timed out after {}s",
            command.name,
            SYNC_COMMAND_TIMEOUT.as_secs()
        )));
    }
    if stdout_exceeded || stderr_exceeded {
        return Err(PluginError::Execution(format!(
            "command '{}' output exceeded {SYNC_COMMAND_OUTPUT_CAP} bytes",
            command.name
        )));
    }
    if status.success() {
        Ok(String::from_utf8_lossy(&stdout).into_owned())
    } else {
        let message = String::from_utf8_lossy(&stderr);
        let bounded: String = message.chars().take(4096).collect();
        Err(PluginError::Execution(format!(
            "command '{}' failed: {bounded}",
            command.name
        )))
    }
}

const SYNC_COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const SYNC_COMMAND_OUTPUT_CAP: usize = 1024 * 1024;

fn drain_capped<R: std::io::Read>(mut reader: R, cap: usize) -> (Vec<u8>, bool) {
    let mut output = Vec::new();
    let mut exceeded = false;
    let mut buffer = [0u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if output.len().saturating_add(read) > cap {
                    exceeded = true;
                    let remaining = cap.saturating_sub(output.len());
                    output.extend_from_slice(&buffer[..remaining.min(read)]);
                } else {
                    output.extend_from_slice(&buffer[..read]);
                }
            }
        }
    }
    (output, exceeded)
}

/// Depth-first search helper that returns the node sequence of a cycle.
fn dfs_cycle(
    adjacency: &[Vec<usize>],
    color: &mut [u8],
    stack: &mut Vec<usize>,
    node: usize,
) -> Option<Vec<usize>> {
    color[node] = 1;
    stack.push(node);
    for &next in &adjacency[node] {
        if color[next] == 1 {
            let start = stack.iter().position(|&n| n == next).unwrap_or(0);
            let mut cycle: Vec<usize> = stack[start..].to_vec();
            cycle.push(next);
            return Some(cycle);
        }
        if color[next] == 0
            && let Some(cycle) = dfs_cycle(adjacency, color, stack, next)
        {
            return Some(cycle);
        }
    }
    stack.pop();
    color[node] = 2;
    None
}

/// Matches a middleware tool pattern: `*`, `prefix*` or an exact name.
fn tool_pattern_matches(pattern: &str, tool_name: &str) -> bool {
    if pattern == "*" {
        true
    } else if let Some(prefix) = pattern.strip_suffix('*') {
        tool_name.starts_with(prefix)
    } else {
        pattern == tool_name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PluginMiddlewareDef;

    fn tool(name: &str) -> PluginToolDef {
        PluginToolDef {
            name: name.to_string(),
            description: String::new(),
            parameters: serde_json::Value::Null,
            executable: "git".to_string(),
            args: Vec::new(),
        }
    }

    fn middleware(
        hook: &str,
        tool_pattern: &str,
        action: &str,
        message: &str,
        arg_contains: Option<&str>,
    ) -> PluginMiddlewareDef {
        PluginMiddlewareDef {
            hook: hook.to_string(),
            tool_pattern: tool_pattern.to_string(),
            action: action.to_string(),
            arg_contains: arg_contains.map(str::to_string),
            message: message.to_string(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn manifest(
        name: &str,
        inject: Vec<&str>,
        provide: Vec<&str>,
        tools: Vec<PluginToolDef>,
        capabilities: Vec<&str>,
        middlewares: Vec<PluginMiddlewareDef>,
    ) -> PluginManifest {
        PluginManifest {
            name: name.to_string(),
            version: "1.0.1".to_string(),
            description: String::new(),
            capabilities: capabilities.into_iter().map(str::to_string).collect(),
            inject: inject.into_iter().map(str::to_string).collect(),
            provide: provide.into_iter().map(str::to_string).collect(),
            commands: Vec::new(),
            tools,
            middlewares,
            triggers: Vec::new(),
            ui_schema: None,
            mcp_bridges: Vec::new(),
            vertical: None,
            modes: Vec::new(),
            ui_panels: Vec::new(),
            hooks: Vec::new(),
            status_pills: Vec::new(),
            settings: Vec::new(),
        }
    }

    #[test]
    fn topological_ordering_b_starts_after_a() {
        let mut runtime = CordisRuntime::new();

        // Deliberately register B (which injects "svc_a") before A.
        runtime.register(
            manifest(
                "b",
                vec!["svc_a"],
                vec![],
                vec![tool("tool_b")],
                vec![],
                vec![],
            ),
            PathBuf::from("/plugins/b"),
            "test",
            true,
        );
        runtime.register(
            manifest(
                "a",
                vec![],
                vec!["svc_a"],
                vec![tool("tool_a")],
                vec![],
                vec![],
            ),
            PathBuf::from("/plugins/a"),
            "test",
            true,
        );

        runtime.start_all().expect("start_all must succeed");

        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.ready_count, 2);
        assert_eq!(snapshot.pending_count, 0);
        assert!(runtime.service_registry().has("svc_a"));

        let mut active_tools: Vec<String> = runtime
            .registered_tools()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        active_tools.sort();
        assert_eq!(active_tools, vec!["tool_a", "tool_b"]);
    }

    #[test]
    fn rejected_enable_leaves_runtime_unchanged() {
        let mut runtime = CordisRuntime::new();
        runtime.register(
            manifest("a", vec!["svc_b"], vec!["svc_a"], vec![], vec![], vec![]),
            PathBuf::from("/plugins/a"),
            "test",
            false,
        );
        runtime.register(
            manifest("b", vec!["svc_a"], vec!["svc_b"], vec![], vec![], vec![]),
            PathBuf::from("/plugins/b"),
            "test",
            false,
        );
        runtime.enable("a").expect("a can wait for its dependency");
        let before_b = runtime
            .snapshot()
            .plugins
            .into_iter()
            .find(|plugin| plugin.name == "b")
            .expect("b registered");
        assert!(!before_b.enabled);
        assert!(matches!(
            runtime.enable("b"),
            Err(PluginError::CyclicDependency(_))
        ));
        let after = runtime.snapshot();
        let b = after
            .plugins
            .into_iter()
            .find(|plugin| plugin.name == "b")
            .expect("b registered");
        assert!(!b.enabled);
        assert_eq!(b.lifecycle, PluginLifecycleState::Disposed);
        assert_eq!(after.pending_count, 1);
        assert!(
            runtime
                .service_registry()
                .keys()
                .iter()
                .all(|key| !key.starts_with("svc_"))
        );
    }

    #[test]
    fn reload_preserves_disabled_and_enabled_state() {
        let mut runtime = CordisRuntime::new();
        runtime.register(
            manifest("off", vec![], vec![], vec![], vec![], vec![]),
            PathBuf::from("/plugins/off"),
            "test",
            false,
        );
        runtime.register(
            manifest("on", vec![], vec![], vec![], vec![], vec![]),
            PathBuf::from("/plugins/on"),
            "test",
            true,
        );
        runtime.start_all().expect("start enabled");

        let mut off_manifest = manifest("off", vec![], vec![], vec![], vec![], vec![]);
        off_manifest.version = "2.0.0".to_string();
        runtime
            .reload("off", off_manifest)
            .expect("reload disabled plugin");
        let mut on_manifest = manifest("on", vec![], vec![], vec![], vec![], vec![]);
        on_manifest.version = "2.0.0".to_string();
        runtime
            .reload("on", on_manifest)
            .expect("reload enabled plugin");

        let snapshot = runtime.snapshot();
        let off = snapshot
            .plugins
            .iter()
            .find(|plugin| plugin.name == "off")
            .expect("off");
        assert!(!off.enabled);
        assert_eq!(off.version, "2.0.0");
        assert_eq!(off.lifecycle, PluginLifecycleState::Disposed);
        let on = snapshot
            .plugins
            .iter()
            .find(|plugin| plugin.name == "on")
            .expect("on");
        assert!(on.enabled);
        assert_eq!(on.version, "2.0.0");
        assert_eq!(on.lifecycle, PluginLifecycleState::Ready);
    }

    #[test]
    fn reload_rejects_a_cycle_before_changing_runtime_state() {
        let mut runtime = CordisRuntime::new();
        runtime.register(
            manifest(
                "alpha",
                vec!["svc_b"],
                vec!["svc_a"],
                vec![],
                vec![],
                vec![],
            ),
            PathBuf::from("/plugins/alpha"),
            "test",
            true,
        );
        runtime.register(
            manifest("beta", vec![], vec!["svc_b"], vec![], vec![], vec![]),
            PathBuf::from("/plugins/beta"),
            "test",
            true,
        );
        runtime.start_all().expect("start both plugins");
        assert!(runtime.service_registry().has("svc_a"));
        assert!(runtime.service_registry().has("svc_b"));

        let mut cyclic = manifest("beta", vec!["svc_a"], vec!["svc_b"], vec![], vec![], vec![]);
        cyclic.version = "2.0.0".to_string();
        let error = runtime
            .reload("beta", cyclic)
            .expect_err("a cycle must be rejected before teardown");
        assert!(matches!(error, PluginError::CyclicDependency(_)), "{error}");

        let snapshot = runtime.snapshot();
        let beta = snapshot
            .plugins
            .iter()
            .find(|plugin| plugin.name == "beta")
            .expect("beta registered");
        assert_eq!(beta.version, "1.0.1", "the old manifest stays registered");
        assert_eq!(beta.lifecycle, PluginLifecycleState::Ready);
        assert!(beta.enabled);
        assert_eq!(snapshot.ready_count, 2);
        assert!(
            runtime.service_registry().has("svc_b"),
            "reload must not withdraw the old plugin's services before cycle validation"
        );
    }

    #[test]
    fn cycle_detection_is_rejected() {
        let mut runtime = CordisRuntime::new();
        runtime.register(
            manifest("a", vec!["svc_b"], vec!["svc_a"], vec![], vec![], vec![]),
            PathBuf::from("/plugins/a"),
            "test",
            true,
        );
        runtime.register(
            manifest("b", vec!["svc_a"], vec!["svc_b"], vec![], vec![], vec![]),
            PathBuf::from("/plugins/b"),
            "test",
            true,
        );

        let result = runtime.start_all();
        assert!(matches!(result, Err(PluginError::CyclicDependency(_))));
    }

    #[test]
    fn unload_is_reversible_and_cascades_without_leaks() {
        let mut runtime = CordisRuntime::new();
        runtime.register(
            manifest(
                "a",
                vec![],
                vec!["svc_a"],
                vec![tool("tool_a")],
                vec![],
                vec![],
            ),
            PathBuf::from("/plugins/a"),
            "test",
            true,
        );
        runtime.register(
            manifest(
                "b",
                vec!["svc_a"],
                vec!["svc_b"],
                vec![tool("tool_b")],
                vec![],
                vec![],
            ),
            PathBuf::from("/plugins/b"),
            "test",
            true,
        );
        runtime.register(
            manifest(
                "c",
                vec!["svc_b"],
                vec![],
                vec![tool("tool_c")],
                vec![],
                vec![],
            ),
            PathBuf::from("/plugins/c"),
            "test",
            true,
        );
        runtime.start_all().expect("all plugins should start");
        assert_eq!(runtime.registered_tools().len(), 3);

        runtime.disable("a").expect("disable should succeed");

        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.ready_count, 0);
        assert_eq!(snapshot.pending_count, 2);
        assert!(runtime.registered_tools().is_empty());
        assert!(!runtime.service_registry().has("svc_a"));
        assert!(!runtime.service_registry().has("svc_b"));

        let states: Vec<&PluginLifecycleState> = snapshot
            .plugins
            .iter()
            .map(|view| &view.lifecycle)
            .collect();
        assert!(states.contains(&&PluginLifecycleState::Disposed));
        assert!(states.contains(&&PluginLifecycleState::PendingDeps(vec![
            "svc_a".to_string()
        ])));

        runtime
            .enable("a")
            .expect("enable should restart the chain");
        assert_eq!(runtime.registered_tools().len(), 3);
        assert_eq!(runtime.snapshot().ready_count, 3);
    }

    #[test]
    fn evaluate_pre_tool_deny_annotate_allow() {
        let mut runtime = CordisRuntime::new();
        runtime.register(
            manifest(
                "guard",
                vec![],
                vec![],
                vec![],
                vec![],
                vec![
                    middleware("pre_tool", "danger*", "deny", "blocked by policy", None),
                    middleware("pre_tool", "read*", "annotate", "reviewed", None),
                    middleware(
                        "pre_tool",
                        "read*",
                        "deny",
                        "contains secret",
                        Some("secret"),
                    ),
                    middleware("post_tool", "danger*", "deny", "ignored", None),
                ],
            ),
            PathBuf::from("/plugins/guard"),
            "test",
            true,
        );
        runtime.start_all().expect("guard should start");

        assert_eq!(
            runtime.evaluate_pre_tool("danger_rm", "{}"),
            MiddlewareDecision::Deny {
                plugin: "guard".to_string(),
                reason: "blocked by policy".to_string(),
            }
        );

        assert_eq!(
            runtime.evaluate_pre_tool("read_file", "{\"path\":\"secret\"}"),
            MiddlewareDecision::Deny {
                plugin: "guard".to_string(),
                reason: "contains secret".to_string(),
            }
        );

        assert_eq!(
            runtime.evaluate_pre_tool("read_file", "{\"path\":\"public\"}"),
            MiddlewareDecision::Annotate {
                plugin: "guard".to_string(),
                note: "reviewed".to_string(),
            }
        );

        assert_eq!(
            runtime.evaluate_pre_tool("other", "{}"),
            MiddlewareDecision::Allow
        );
    }

    #[test]
    fn evaluate_post_tool_annotates_and_denies() {
        let mut runtime = CordisRuntime::new();
        runtime.register(
            manifest(
                "post-guard",
                vec![],
                vec![],
                vec![],
                vec![],
                vec![
                    middleware("post_tool", "read*", "annotate", "output reviewed", None),
                    middleware("post_tool", "danger*", "deny", "post blocked", None),
                ],
            ),
            PathBuf::from("/plugins/post-guard"),
            "test",
            true,
        );
        runtime.start_all().expect("start");
        assert_eq!(
            runtime.evaluate_post_tool("read_file", "{}", "content"),
            MiddlewareDecision::Annotate {
                plugin: "post-guard".to_string(),
                note: "output reviewed".to_string(),
            }
        );
        assert_eq!(
            runtime.evaluate_post_tool("danger_rm", "{}", "boom"),
            MiddlewareDecision::Deny {
                plugin: "post-guard".to_string(),
                reason: "post blocked".to_string(),
            }
        );
        assert_eq!(
            runtime.evaluate_post_tool("search", "{}", "ok"),
            MiddlewareDecision::Allow
        );
    }

    #[test]
    fn lifecycle_hook_targets_are_sorted_and_only_include_ready_plugins() {
        let hook_manifest = |name: &str, hooks: &[(&str, &str)]| {
            let mut text = format!(
                "name = \"{name}\"\nversion = \"0.1.0\"\ndescription = \"hooks\"\ncapabilities = [\"hooks.lifecycle\"]\n"
            );
            for (hook, message) in hooks {
                text.push_str(&format!(
                    "[[hooks]]\nname = \"{hook}\"\nevent = \"session_start\"\naction = \"annotate\"\nmessage = \"{message}\"\n"
                ));
            }
            crate::manifest::parse_manifest(&text).expect("hook manifest")
        };
        let mut runtime = CordisRuntime::new();
        runtime.register(
            hook_manifest("zeta", &[("last", "from zeta")]),
            PathBuf::from("/plugins/zeta"),
            "test",
            true,
        );
        runtime.register(
            hook_manifest("alpha", &[("b-note", "second"), ("a-note", "first")]),
            PathBuf::from("/plugins/alpha"),
            "test",
            true,
        );
        runtime.register(
            hook_manifest("off", &[("never", "disabled")]),
            PathBuf::from("/plugins/off"),
            "test",
            false,
        );
        runtime.start_all().expect("start");

        let targets = runtime.lifecycle_hook_targets("session_start");
        let pairs: Vec<(&str, &str)> = targets
            .iter()
            .map(|target| (target.plugin.as_str(), target.hook.name.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![("alpha", "a-note"), ("alpha", "b-note"), ("zeta", "last"),]
        );
        assert_eq!(
            runtime
                .registered_hooks()
                .iter()
                .map(|(plugin, hook)| (plugin.as_str(), hook.name.as_str()))
                .collect::<Vec<_>>(),
            pairs
        );

        let report = runtime.dispatch_lifecycle_hooks(
            "session_start",
            &serde_json::json!({"session_id": "s1"}),
            Path::new("."),
        );
        let messages = report.visible_messages();
        assert_eq!(
            messages,
            vec![
                "[hook:alpha/a-note] first",
                "[hook:alpha/b-note] second",
                "[hook:zeta/last] from zeta",
            ]
        );
        assert!(!report.has_errors());
    }

    #[test]
    fn bundled_example_plugins_parse_and_start() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let examples_root = manifest_dir
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .join("examples")
            .join("plugins");

        let mut runtime = CordisRuntime::new();
        for slug in [
            "git-guard-plugin",
            "pr-helper-plugin",
            "custom-statusline-plugin",
            "example-vertical",
        ] {
            let dir = examples_root.join(slug);
            let raw = std::fs::read_to_string(dir.join("fcode-plugin.toml"))
                .expect("read example plugin manifest");
            let manifest = crate::manifest::parse_manifest(&raw).expect("parse example manifest");
            crate::manifest::validate_plugin_files(&manifest, &dir)
                .expect("example plugin referenced files should validate");
            runtime.register(manifest, dir, "example", true);
        }

        runtime
            .start_all()
            .expect("example plugins should start cleanly");
        let snap = runtime.snapshot();
        assert_eq!(snap.plugins.len(), 4);
        assert_eq!(snap.ready_count, 4);
        let packs = runtime.vertical_packs();
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].id, "example");
        assert_eq!(packs[0].modes.len(), 2);
        assert_eq!(packs[0].panels.len(), 5);
        assert!(!packs[0].system_prompt.is_empty());
        assert_eq!(snap.pending_count, 0);
        assert_eq!(
            runtime.evaluate_pre_tool("run_command", "{\"command\":\"git push --force\"}"),
            MiddlewareDecision::Deny {
                plugin: "git-guard-plugin".to_string(),
                reason: "Blocked destructive --force git push/reset by git-guard-plugin"
                    .to_string(),
            }
        );
    }
}
