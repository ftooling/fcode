// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fcode_provider::ConnectMethod;

#[derive(Debug, Clone)]
pub struct PendingDeviceFlow {
    pub flow_id: String,
    pub provider_id: String,
    pub method: ConnectMethod,
    pub device_code: String,
    pub interval_secs: u64,
    pub expires_at: Instant,
    pub verification_url: Option<String>,
    pub oauth: fcode_provider::OAuthConfig,
}

#[derive(Debug, Clone)]
pub struct PendingBrowserFlow {
    pub flow_id: String,
    pub provider_id: String,
    pub method: ConnectMethod,
    pub expires_at: Instant,
    pub verification_url: Option<String>,
    pub oauth: fcode_provider::OAuthConfig,
}

#[derive(Debug, Clone)]
pub enum PendingConnectFlow {
    Device(PendingDeviceFlow),
    Browser(PendingBrowserFlow),
}

impl PendingConnectFlow {
    pub fn provider_id(&self) -> &str {
        match self {
            Self::Device(v) => &v.provider_id,
            Self::Browser(v) => &v.provider_id,
        }
    }
    pub fn method(&self) -> ConnectMethod {
        match self {
            Self::Device(v) => v.method,
            Self::Browser(v) => v.method,
        }
    }
    pub fn expires_at(&self) -> Instant {
        match self {
            Self::Device(v) => v.expires_at,
            Self::Browser(v) => v.expires_at,
        }
    }
    pub fn verification_url(&self) -> Option<&str> {
        match self {
            Self::Device(v) => v.verification_url.as_deref(),
            Self::Browser(v) => v.verification_url.as_deref(),
        }
    }
}

#[derive(Clone, Default)]
pub struct ConnectFlowStore {
    inner: Arc<Mutex<BTreeMap<String, PendingConnectFlow>>>,
}

impl ConnectFlowStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&self, id: String, flow: PendingConnectFlow) {
        let mut guard = self.inner.lock().expect("connect flow store poisoned");
        guard.insert(id, flow);
    }

    pub fn get(&self, id: &str) -> Option<PendingConnectFlow> {
        let guard = self.inner.lock().expect("connect flow store poisoned");
        guard.get(id).cloned()
    }

    pub fn remove(&self, id: &str) -> Option<PendingConnectFlow> {
        let mut guard = self.inner.lock().expect("connect flow store poisoned");
        guard.remove(id)
    }

    pub fn cleanup_expired(&self) {
        let now = Instant::now();
        let mut guard = self.inner.lock().expect("connect flow store poisoned");
        guard.retain(|_, flow| flow.expires_at() > now);
    }
}
