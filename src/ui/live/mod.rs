mod constants;
#[cfg(test)]
mod tests;
mod types;
mod utils;

use super::{UserEvent, controller::Status};
use crate::config;
use std::sync::Arc;
use tao::event_loop::EventLoopProxy;
use tokio::{runtime::Runtime, sync::watch};
pub(super) use types::{Feed, Message, Window};

impl Feed {
    pub(super) fn new(rt: &Runtime, proxy: EventLoopProxy<UserEvent>) -> Self {
        let state = watch::Sender::new(utils::snapshot(Status::Stopped, None));
        let metrics = watch::Sender::new(String::new());
        let diagnosis = watch::Sender::new(constants::WAITING.to_owned());
        let opened = Arc::default();
        rt.spawn(utils::sample(
            state.subscribe(),
            metrics.clone(),
            move |summary| proxy.send_event(UserEvent::Metrics(summary)).is_ok(),
        ));
        rt.spawn(utils::diagnose(
            state.subscribe(),
            diagnosis.clone(),
            Arc::clone(&opened),
        ));
        Self {
            state,
            metrics,
            diagnosis,
            opened,
        }
    }

    pub(super) fn error(&self) -> Option<String> {
        self.state.borrow().error.clone()
    }

    pub(super) fn publish(&self, status: Status, error: Option<String>) {
        let next = utils::snapshot(status, error);
        self.state.send_if_modified(|old| {
            if old.status == next.status
                && Arc::ptr_eq(&old.cfg, &next.cfg)
                && old.disabled == next.disabled
                && old.error == next.error
            {
                return false;
            }
            *old = next;
            true
        });
    }

    pub(super) async fn open(
        &self,
        window: Window,
        proxy: EventLoopProxy<UserEvent>,
    ) -> anyhow::Result<()> {
        use std::process::Stdio;
        let mut child = tokio::process::Command::new(std::env::current_exe()?)
            .arg("--settings-window")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let result = tokio::select! {
            result=child.wait()=>return utils::exit_status(result?),
            result=utils::stream(self,window,proxy,&mut input,output)=>result,
        };
        drop(input);
        if let Err(e) = result
            && !utils::disconnected(&e)
        {
            return Err(e);
        }
        utils::exit_status(child.wait().await?)
    }
}

pub(super) fn check_base(base: &serde_json::Value) -> anyhow::Result<()> {
    if *base != serde_json::to_value(&*config::config())? {
        anyhow::bail!(constants::CHANGED)
    }
    Ok(())
}
