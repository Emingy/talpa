use super::super::live::Message;
use serde_json::Value;

#[derive(Default)]
pub(super) struct Editor {
    pub(super) fields: Value,
    pub(super) base: Value,
    pub(super) alternative: Option<Value>,
    pub(super) disabled: Vec<String>,
    pub(super) saving: bool,
    pub(super) error: String,
    pub(super) report: Option<String>,
    pub(super) inbox: Option<std::sync::mpsc::Receiver<Message>>,
}
