use super::*;
use crate::{config::Config, ui::controller::Status};
use std::sync::Arc;

#[test]
fn disconnected_report_drops_old_metrics() {
    let mut state = types::State {
        status: Status::Stopped,
        error: None,
        cfg: Arc::new(Config::default()),
        disabled: vec![],
    };
    assert_eq!(utils::details(&state, "old"), constants::STOPPED);
    state.status = Status::Error;
    state.error = Some("test".into());
    let text = utils::details(&state, "old");
    assert!(text.contains("test"));
    assert!(!text.contains("old"));
}

fn feed() -> Feed {
    use tokio::sync::watch;
    Feed {
        state: watch::Sender::new(types::State {
            status: Status::Stopped,
            error: None,
            cfg: Arc::new(Config::default()),
            disabled: vec![],
        }),
        metrics: watch::Sender::new(String::new()),
        diagnosis: watch::Sender::new("outdated".into()),
        opened: Arc::default(),
    }
}

#[tokio::test]
async fn reports_stream_updates_and_release_subscriptions() {
    use tokio::io::{AsyncBufReadExt, BufReader, duplex};
    let feed = feed();
    let worker = feed.clone();
    let (reader, mut writer) = duplex(8192);
    let task =
        tokio::spawn(
            async move { utils::reports(&worker, Window::Diagnostics, &mut writer).await },
        );
    let mut lines = BufReader::new(reader).lines();
    let check = async {
        let first = lines.next_line().await.unwrap().unwrap();
        assert!(first.contains(constants::WAITING));
        assert!(!first.contains("outdated"));
        feed.metrics.send_replace("active TCP".into());
        assert!(
            lines
                .next_line()
                .await
                .unwrap()
                .unwrap()
                .contains("active TCP")
        );
        feed.diagnosis.send_replace("DNS OK".into());
        let next = lines.next_line().await.unwrap().unwrap();
        assert!(next.contains("DNS OK") && next.contains("active TCP"));
        task.abort();
        let _ = task.await;
        assert!(feed.metrics.is_closed() && feed.diagnosis.is_closed());
    };
    tokio::time::timeout(std::time::Duration::from_secs(2), check)
        .await
        .unwrap();
}

#[tokio::test]
async fn status_transitions_wake_subscribers_between_ticks() {
    let feed = feed();
    let mut metrics = feed.metrics.subscribe();
    let task = tokio::spawn(utils::sample(
        feed.state.subscribe(),
        feed.metrics.clone(),
        |_| true,
    ));
    let check = async {
        metrics.changed().await.unwrap();
        feed.state.send_modify(|s| s.status = Status::Processing);
        metrics.changed().await.unwrap();
        assert_eq!(*metrics.borrow_and_update(), constants::PROCESSING);
        feed.state.send_modify(|s| s.status = Status::Stopped);
        metrics.changed().await.unwrap();
        assert_eq!(*metrics.borrow_and_update(), constants::STOPPED);
    };
    tokio::time::timeout(constants::SAMPLE, check)
        .await
        .unwrap();
    task.abort();
}

#[tokio::test]
async fn tray_ticks_without_an_open_report() {
    let feed = feed();
    feed.state.send_modify(|s| s.status = Status::Running);
    let (sender, mut ticks) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(utils::sample(
        feed.state.subscribe(),
        feed.metrics.clone(),
        move |text| sender.send(text).is_ok(),
    ));
    let tick = async {
        for _ in 0..2 {
            assert!(ticks.recv().await.unwrap().contains("KiB/s"));
        }
    };
    tokio::time::timeout(constants::SAMPLE * 3, tick)
        .await
        .unwrap();
    assert!(feed.metrics.borrow().is_empty());
    assert!(feed.diagnosis.is_closed());
    task.abort();
}
