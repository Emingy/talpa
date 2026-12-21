use super::super::controller::Status;
use crate::config::Config;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::{Notify, watch};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Window {
    Settings,
    Metrics,
    Diagnostics,
}

#[derive(Serialize, Deserialize)]
pub(in crate::ui) enum Message {
    Settings(Value, Vec<String>),
    Report(String),
    Saved,
    Rejected(String),
}

#[derive(Clone)]
pub(super) struct State {
    pub(super) status: Status,
    pub(super) error: Option<String>,
    pub(super) cfg: Arc<Config>,
    pub(super) disabled: Vec<String>,
}

#[derive(Clone)]
pub(in crate::ui) struct Feed {
    pub(super) state: watch::Sender<State>,
    pub(super) metrics: watch::Sender<String>,
    pub(super) diagnosis: watch::Sender<String>,
    pub(super) opened: Arc<Notify>,
}
