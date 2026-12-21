use super::{constants::*, types::*};
use crate::{
    config,
    core::{socks::Proxy, stats},
    diagnostics,
    ui::{UserEvent, controller::Status},
};
use anyhow::Result;
use std::{io::ErrorKind, sync::Arc};
use tao::event_loop::EventLoopProxy;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    sync::{Notify, oneshot, watch},
    time::{self, MissedTickBehavior},
};

pub(super) fn snapshot(status: Status, error: Option<String>) -> State {
    let cfg = config::config();
    let disabled = cfg
        .masks()
        .into_iter()
        .filter(|mask| !config::domain_enabled(mask))
        .collect();
    State {
        status,
        error,
        cfg,
        disabled,
    }
}

pub(super) fn details(state: &State, summary: &str) -> String {
    let mut rows = Vec::new();
    if let Some(error) = &state.error {
        rows.push(error.clone());
    }
    match state.status {
        Status::Stopped => rows.push(STOPPED.into()),
        Status::Processing => rows.push(PROCESSING.into()),
        Status::Error => rows.push(FAILED.into()),
        Status::Running => {
            rows.extend([diagnostics::health(), summary.into()]);
            rows.extend(Proxy::summary());
            rows.extend(stats::details());
        }
    }
    rows.join("\n")
}

pub(super) async fn sample(
    mut state: watch::Receiver<State>,
    metrics: watch::Sender<String>,
    notify: impl Fn(String) -> bool,
) {
    let mut clock = time::interval(SAMPLE);
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        let tick = tokio::select! {
            _=clock.tick()=>true,
            changed=state.changed()=>{if changed.is_err(){break;} false}
        };
        let current = state.borrow_and_update().clone();
        let running = current.status == Status::Running;
        if tick && running {
            stats::sample();
        }
        let summary = if running {
            stats::summary()
        } else {
            String::new()
        };
        if metrics.receiver_count() > 0 {
            metrics.send_replace(details(&current, &summary));
        }
        if running && !notify(summary) {
            break;
        }
    }
}

pub(super) async fn diagnose(
    mut state: watch::Receiver<State>,
    result: watch::Sender<String>,
    opened: Arc<Notify>,
) {
    loop {
        if result.is_closed() {
            opened.notified().await;
        }
        if result.is_closed() {
            continue;
        }
        let current = state.borrow_and_update().clone();
        if current.status == Status::Processing {
            result.send_replace(PROCESSING.into());
            tokio::select! {
                _=result.closed()=>{},
                change=state.changed()=>if change.is_err(){break;},
            }
            continue;
        }
        result.send_replace(WAITING.into());
        tokio::select! {
            _=result.closed()=>{},
            change=state.changed()=>if change.is_err(){break;},
            _=probe(&current,&result)=>{}
        }
    }
}

async fn probe(state: &State, result: &watch::Sender<String>) {
    let mut clock = time::interval(PROBE);
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        clock.tick().await;
        let report = diagnostics::report(&state.cfg.probe_domain);
        let text = match time::timeout(PROBE, report).await {
            Ok(Ok(text)) => text,
            Ok(Err(e)) => e.to_string(),
            Err(_) => TIMEOUT.into(),
        };
        result.send_replace(text);
    }
}

pub(super) async fn stream(
    feed: &Feed,
    window: Window,
    proxy: EventLoopProxy<UserEvent>,
    input: &mut ChildStdin,
    output: ChildStdout,
) -> Result<()> {
    if window == Window::Settings {
        return edit(feed.state.subscribe(), proxy, input, output).await;
    }
    reports(feed, window, input).await
}

pub(super) async fn reports(
    feed: &Feed,
    window: Window,
    input: &mut (impl tokio::io::AsyncWrite + Unpin),
) -> Result<()> {
    let mut metrics = feed.metrics.subscribe();
    let mut diagnosis = (window == Window::Diagnostics).then(|| {
        if feed.diagnosis.is_closed() {
            feed.diagnosis.send_replace(WAITING.into());
        }
        feed.diagnosis.subscribe()
    });
    if diagnosis.is_some() {
        feed.opened.notify_one();
    }
    let initial = feed.state.borrow().clone();
    let mut text = details(&initial, &stats::summary());
    loop {
        let message = match &mut diagnosis {
            Some(rx) => format!("{}\n\n{}", rx.borrow_and_update().as_str(), text),
            None => text.clone(),
        };
        send(input, Message::Report(message)).await?;
        tokio::select! {
            changed=metrics.changed()=>{changed?;text=metrics.borrow_and_update().clone();}
            changed=async{diagnosis.as_mut().unwrap().changed().await},if diagnosis.is_some()=>{changed?;}
        }
    }
}

async fn edit(
    mut state: watch::Receiver<State>,
    proxy: EventLoopProxy<UserEvent>,
    input: &mut ChildStdin,
    output: ChildStdout,
) -> Result<()> {
    let mut lines = BufReader::new(output).lines();
    loop {
        let current = state.borrow_and_update().clone();
        send(
            input,
            Message::Settings(serde_json::to_value(&*current.cfg)?, current.disabled),
        )
        .await?;
        let line = tokio::select! {
            changed=state.changed()=>{changed?;continue;},
            line=lines.next_line()=>line?
        };
        let Some(line) = line else {
            return Ok(());
        };
        let (base, next) = serde_json::from_str(&line)?;
        let (reply, ack) = oneshot::channel();
        proxy
            .send_event(UserEvent::Settings(base, next, reply))
            .map_err(|_| std::io::Error::from(ErrorKind::BrokenPipe))?;
        match ack.await? {
            Ok(()) => return send(input, Message::Saved).await,
            Err(error) => send(input, Message::Rejected(error)).await?,
        }
    }
}

async fn send(input: &mut (impl tokio::io::AsyncWrite + Unpin), message: Message) -> Result<()> {
    let mut bytes = serde_json::to_vec(&message)?;
    bytes.push(b'\n');
    input.write_all(&bytes).await?;
    Ok(())
}

pub(super) fn disconnected(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| matches!(e.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset))
}

pub(super) fn exit_status(status: std::process::ExitStatus) -> Result<()> {
    if !status.success() {
        return Err(std::io::Error::other(status.to_string()).into());
    }
    Ok(())
}
