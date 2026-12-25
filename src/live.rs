//! Open connections that get what plugins send: server-sent events, WebSockets and chunked
//! answers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// The most bytes that wait for one client; who is further behind gets nothing new.
pub const MOST_WAITING: usize = 4 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Text { event: Option<String>, text: String },
    Binary(Vec<u8>),
    Close,
}

impl Message {
    fn size(&self) -> usize {
        let bytes = match self {
            Message::Text { event, text } => text.len() + event.as_ref().map_or(0, String::len),
            Message::Binary(data) => data.len(),
            Message::Close => 0,
        };
        // So that many small messages have a limit too.
        bytes + 64
    }
}

/// Which connections a message is for.
#[derive(Clone, Debug)]
pub enum Target {
    Channel(String),
    Socket(u64),
}

struct Client {
    plugin: String,
    channel: String,
    sender: UnboundedSender<Message>,
    waiting: Arc<AtomicUsize>,
}

impl Client {
    fn is(&self, plugin: &str, id: u64, target: &Target) -> bool {
        self.plugin == plugin
            && match target {
                Target::Channel(name) => &self.channel == name,
                Target::Socket(socket) => *socket == id,
            }
    }
}

#[derive(Default)]
pub struct Hub {
    last: AtomicU64,
    clients: Mutex<HashMap<u64, Client>>,
}

/// The receiving end of one connection; dropping it takes the connection out.
pub struct Inbox {
    pub id: u64,
    hub: Arc<Hub>,
    receiver: UnboundedReceiver<Message>,
    waiting: Arc<AtomicUsize>,
}

impl Inbox {
    /// The next message; `None` once the connection is closed.
    pub fn poll_recv(
        &mut self,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Message>> {
        let polled = self.receiver.poll_recv(context);
        if let std::task::Poll::Ready(Some(message)) = &polled {
            self.waiting.fetch_sub(message.size(), Ordering::Relaxed);
        }
        polled.map(|m| m.filter(|m| *m != Message::Close))
    }

    pub async fn recv(&mut self) -> Option<Message> {
        std::future::poll_fn(|context| self.poll_recv(context)).await
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.hub.lock().remove(&self.id);
    }
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, HashMap<u64, Client>> {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn join(self: &Arc<Self>, plugin: &str, channel: &str) -> Inbox {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (sender, receiver) = unbounded_channel();
        let waiting = Arc::new(AtomicUsize::new(0));
        let client = Client {
            plugin: plugin.to_owned(),
            channel: channel.to_owned(),
            sender,
            waiting: Arc::clone(&waiting),
        };
        self.lock().insert(id, client);
        Inbox {
            id,
            hub: Arc::clone(self),
            receiver,
            waiting,
        }
    }

    /// Sends to the plugin's own connections; how many got it and how many were too far behind.
    pub fn send(&self, plugin: &str, target: &Target, message: &Message) -> (u32, u32) {
        let size = message.size();
        let (mut sent, mut full) = (0, 0);
        for (id, client) in self.lock().iter() {
            if !client.is(plugin, *id, target) {
                continue;
            }
            if client.waiting.load(Ordering::Relaxed) + size > MOST_WAITING {
                full += 1;
                continue;
            }
            client.waiting.fetch_add(size, Ordering::Relaxed);
            if client.sender.send(message.clone()).is_ok() {
                sent += 1;
            }
        }
        (sent, full)
    }

    /// Ends the connections `which` names; they still get what waits for them.
    fn end(&self, which: impl Fn(u64, &Client) -> bool) -> u32 {
        let mut closed = 0;
        self.lock().retain(|id, client| {
            let ends = which(*id, client);
            if ends {
                client
                    .waiting
                    .fetch_add(Message::Close.size(), Ordering::Relaxed);
                let _ = client.sender.send(Message::Close);
                closed += 1;
            }
            !ends
        });
        closed
    }

    pub fn close(&self, plugin: &str, target: &Target) -> u32 {
        self.end(|id, client| client.is(plugin, id, target))
    }

    pub fn close_plugin(&self, plugin: &str) {
        self.end(|_, client| client.plugin == plugin);
    }

    pub fn close_all(&self) {
        self.end(|_, _| true);
    }
}

#[cfg(test)]
mod tests {
    use std::task::{Context, Poll, Waker};

    use super::*;

    fn next(inbox: &mut Inbox) -> Poll<Option<Message>> {
        inbox.poll_recv(&mut Context::from_waker(Waker::noop()))
    }

    fn text(t: &str) -> Message {
        Message::Text {
            event: None,
            text: t.to_owned(),
        }
    }

    #[test]
    fn a_plugin_reaches_only_its_own_connections() {
        let hub = Arc::new(Hub::default());
        let mut a = hub.join("a", "news");
        let mut b = hub.join("b", "news");
        let news = Target::Channel("news".to_owned());
        assert_eq!(hub.send("a", &news, &text("hi")), (1, 0));
        assert_eq!(hub.send("a", &Target::Socket(b.id), &text("x")), (0, 0));
        assert_eq!(next(&mut a), Poll::Ready(Some(text("hi"))));
        assert_eq!(next(&mut b), Poll::Pending);
        assert_eq!(hub.close("a", &news), 1);
        assert_eq!(next(&mut a), Poll::Ready(None));
        hub.close_all();
        assert_eq!(next(&mut b), Poll::Ready(None));
    }

    #[test]
    fn a_slow_client_gets_nothing_new() {
        let hub = Arc::new(Hub::default());
        let mut slow = hub.join("a", "c");
        let big = Message::Binary(vec![0; 1 << 20]);
        let target = Target::Socket(slow.id);
        let results: Vec<_> = (0..5).map(|_| hub.send("a", &target, &big)).collect();
        assert_eq!(results, [(1, 0), (1, 0), (1, 0), (0, 1), (0, 1)]);
        assert!(matches!(next(&mut slow), Poll::Ready(Some(_))));
        assert_eq!(hub.send("a", &target, &big), (1, 0));
        drop(slow);
        assert_eq!(hub.send("a", &target, &big), (0, 0));
    }
}
