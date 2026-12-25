use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use tokio::io::{AsyncReadExt, DuplexStream};
use tokio::sync::watch;

use super::super::ended::ended;
use super::*;
use crate::live::{Hub, Target};

/// A plugin that takes its time and counts what it gets.
#[derive(Clone, Default)]
struct Plugin {
    messages: Arc<AtomicUsize>,
    closed: Arc<AtomicUsize>,
}

impl Peer for Plugin {
    async fn note(&self, _: u64, event: &'static str) {
        if event == "close" {
            self.closed.fetch_add(1, Ordering::Relaxed);
        }
    }

    async fn message(&self, _: u64, _: (&'static str, Data)) -> bool {
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.messages.fetch_add(1, Ordering::Relaxed);
        true
    }
}

/// The frames of `count` short text messages, masked with zeros as a client sends them.
fn messages(count: usize) -> Vec<u8> {
    [0x81, 0x82, 0, 0, 0, 0, b'h', b'i'].repeat(count)
}

/// Ends the login while messages wait for the plugin and the client reads nothing.
#[test]
fn nothing_passes_once_the_login_ended_although_the_client_does_not_read() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (mut client, server) = tokio::io::duplex(64 << 10);
        let socket =
            WebSocketStream::<DuplexStream>::from_raw_socket(server, Role::Server, None).await;
        let hub = Hub::default();
        let inbox = hub.join("a", "c", None).unwrap();
        // More than the connection holds: sending gets stuck.
        let big = Message::Binary(vec![0; 1 << 20].into());
        hub.send("a", &Target::Channel("c".to_owned()), &big);
        let holds = Arc::new(AtomicBool::new(true));
        let sessions = watch::Sender::new(());
        let asked = Arc::clone(&holds);
        let still = Box::new(move || asked.load(Ordering::Relaxed));
        let login = ended(still, sessions.subscribe());
        let plugin = Plugin::default();
        let talk = tokio::spawn(converse(plugin.clone(), socket, inbox, login));
        tokio::io::AsyncWriteExt::write_all(&mut client, &messages(100))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        holds.store(false, Ordering::Relaxed);
        sessions.send_replace(());
        let ended_at = Instant::now();
        tokio::time::timeout(Duration::from_secs(3), talk)
            .await
            .expect("the socket ends at once")
            .unwrap();
        assert!(ended_at.elapsed() < Duration::from_secs(2));
        let got = plugin.messages.load(Ordering::Relaxed);
        assert!(got > 0 && got < 100, "{got}");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(plugin.messages.load(Ordering::Relaxed), got);
        assert_eq!(plugin.closed.load(Ordering::Relaxed), 1);
        // The connection is gone: what was on its way arrives, then the end.
        let mut rest = Vec::new();
        tokio::time::timeout(Duration::from_secs(1), client.read_to_end(&mut rest))
            .await
            .expect("the connection is closed")
            .unwrap();
        assert!(rest.len() < 1 << 20);
    });
}
