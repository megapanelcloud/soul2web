//! Open connections that get what plugins send: server-sent events, WebSockets and chunked
//! answers. Every plugin has its own list, so that sending to thousands of one plugin's viewers
//! holds up no other.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bytes::Bytes;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// The most bytes that wait for one client; who is further behind gets nothing new.
pub const MOST_WAITING: usize = 4 << 20;
/// The most a plugin may have kept for newcomers: messages, and their bytes.
const MOST_KEPT: usize = 1024;
const MOST_KEPT_BYTES: usize = 8 << 20;
/// What one channel keeps. Below [`MOST_WAITING`], so that a newcomer gets all of it and still
/// has room for what is sent meanwhile.
const MOST_KEPT_CHANNEL: usize = 3 << 20;

/// Cheap to clone: a message goes to every client of a channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Text {
        event: Option<Arc<str>>,
        text: Arc<str>,
    },
    Binary(Bytes),
    Close,
}

impl Message {
    fn size(&self) -> usize {
        let bytes = match self {
            Message::Text { event, text } => text.len() + event.as_ref().map_or(0, |e| e.len()),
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
    channel: String,
    /// It came to the plugin's own address.
    own: bool,
    sender: UnboundedSender<Message>,
    waiting: Arc<AtomicUsize>,
}

impl Client {
    fn is(&self, id: u64, target: &Target) -> bool {
        match target {
            Target::Channel(name) => &self.channel == name,
            Target::Socket(socket) => *socket == id,
        }
    }

    /// Queues a message unless the client is too far behind.
    fn take(&self, message: &Message) -> bool {
        let size = message.size();
        if self.waiting.load(Ordering::Relaxed) + size > MOST_WAITING {
            return false;
        }
        self.waiting.fetch_add(size, Ordering::Relaxed);
        let _ = self.sender.send(message.clone());
        true
    }
}

#[derive(Default)]
struct Plugin {
    clients: HashMap<u64, Client>,
    /// The latest kept message by channel and event name.
    kept: BTreeMap<(String, String), Message>,
}

impl Plugin {
    fn send(&self, target: &Target, message: &Message) -> (u32, u32) {
        let (mut sent, mut full) = (0, 0);
        for (_, client) in self.clients.iter().filter(|(id, c)| c.is(**id, target)) {
            if client.take(message) {
                sent += 1;
            } else {
                full += 1;
            }
        }
        (sent, full)
    }

    /// Ends the connections `which` names; they still get what waits for them.
    fn end(&mut self, which: impl Fn(u64, &Client) -> bool) -> u32 {
        let mut closed = 0;
        self.clients.retain(|id, client| {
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
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
pub struct Hub {
    last: AtomicU64,
    plugins: Mutex<HashMap<String, Arc<Mutex<Plugin>>>>,
}

/// The receiving end of one connection; dropping it takes the connection out.
pub struct Inbox {
    pub id: u64,
    plugin: Arc<Mutex<Plugin>>,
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
        locked(&self.plugin).clients.remove(&self.id);
    }
}

impl Hub {
    fn plugin(&self, id: &str) -> Arc<Mutex<Plugin>> {
        let mut plugins = locked(&self.plugins);
        if let Some(plugin) = plugins.get(id) {
            return Arc::clone(plugin);
        }
        Arc::clone(plugins.entry(id.to_owned()).or_default())
    }

    fn known(&self, id: &str) -> Option<Arc<Mutex<Plugin>>> {
        locked(&self.plugins).get(id).map(Arc::clone)
    }

    /// Adds a connection; what is kept for its channel waits for it. `most_own` limits the
    /// connections of the plugin's own address: `None` when this one is of it and too many are.
    pub fn join(&self, plugin: &str, channel: &str, most_own: Option<u32>) -> Option<Inbox> {
        let shared = self.plugin(plugin);
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (sender, receiver) = unbounded_channel();
        let waiting = Arc::new(AtomicUsize::new(0));
        let client = Client {
            channel: channel.to_owned(),
            own: most_own.is_some(),
            sender,
            waiting: Arc::clone(&waiting),
        };
        let mut state = locked(&shared);
        if let Some(most) = most_own
            && state.clients.values().filter(|c| c.own).count() >= most as usize
        {
            return None;
        }
        // Under the same lock as sending: nothing newer arrives before what is older.
        let mine = state.kept.iter().filter(|((c, _), _)| c == channel);
        for (_, message) in mine {
            client.take(message);
        }
        state.clients.insert(id, client);
        drop(state);
        Some(Inbox {
            id,
            plugin: shared,
            receiver,
            waiting,
        })
    }

    /// Sends to the plugin's own connections; how many got it and how many were too far behind.
    pub fn send(&self, plugin: &str, target: &Target, message: &Message) -> (u32, u32) {
        self.known(plugin)
            .map_or((0, 0), |p| locked(&p).send(target, message))
    }

    /// Like [`Hub::send`] to a channel, and keeps the message for those who join later.
    /// `None` when the channel or the plugin would keep too much; nothing is sent then.
    pub fn keep(&self, plugin: &str, channel: &str, message: Message) -> Option<(u32, u32)> {
        let event = match &message {
            Message::Text { event, .. } => event.as_deref().unwrap_or("").to_owned(),
            _ => String::new(),
        };
        let shared = self.plugin(plugin);
        let mut state = locked(&shared);
        let key = (channel.to_owned(), event);
        let (mut count, mut bytes, mut here) = (0, message.size(), message.size());
        for ((of, _), other) in state.kept.iter().filter(|(k, _)| **k != key) {
            count += 1;
            bytes += other.size();
            if of == channel {
                here += other.size();
            }
        }
        if count >= MOST_KEPT || bytes > MOST_KEPT_BYTES || here > MOST_KEPT_CHANNEL {
            return None;
        }
        let sent = state.send(&Target::Channel(channel.to_owned()), &message);
        state.kept.insert(key, message);
        Some(sent)
    }

    /// How many connections are open; all of the plugin's without a target.
    pub fn count(&self, plugin: &str, target: Option<&Target>) -> u32 {
        let count = self.known(plugin).map_or(0, |plugin| {
            let state = locked(&plugin);
            let which = state.clients.iter();
            which
                .filter(|(id, c)| target.is_none_or(|t| c.is(**id, t)))
                .count()
        });
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    fn end(&self, plugin: &str, which: impl Fn(u64, &Client) -> bool) -> u32 {
        self.known(plugin).map_or(0, |p| locked(&p).end(which))
    }

    /// Ends connections; a channel also forgets what it kept.
    pub fn close(&self, plugin: &str, target: &Target) -> u32 {
        if let (Target::Channel(name), Some(shared)) = (target, self.known(plugin)) {
            locked(&shared)
                .kept
                .retain(|(channel, _), _| channel != name);
        }
        self.end(plugin, |id, client| client.is(id, target))
    }

    /// Ends the connections that came to the plugin's own address.
    pub fn close_own(&self, plugin: &str) {
        self.end(plugin, |_, client| client.own);
    }

    pub fn close_plugin(&self, plugin: &str) {
        if let Some(shared) = self.known(plugin) {
            let mut state = locked(&shared);
            state.kept.clear();
            state.end(|_, _| true);
        }
    }

    pub fn close_all(&self) {
        let all: Vec<_> = locked(&self.plugins).values().map(Arc::clone).collect();
        for plugin in all {
            locked(&plugin).end(|_, _| true);
        }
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
            text: t.into(),
        }
    }

    fn event(name: &str, t: &str) -> Message {
        Message::Text {
            event: Some(name.into()),
            text: t.into(),
        }
    }

    fn join(hub: &Hub, plugin: &str, channel: &str) -> Inbox {
        hub.join(plugin, channel, None).unwrap()
    }

    #[test]
    fn a_plugin_reaches_only_its_own_connections() {
        let hub = Hub::default();
        let mut a = join(&hub, "a", "news");
        let mut b = join(&hub, "b", "news");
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
        let hub = Hub::default();
        let mut slow = join(&hub, "a", "c");
        let big = Message::Binary(vec![0; 1 << 20].into());
        let target = Target::Socket(slow.id);
        let results: Vec<_> = (0..5).map(|_| hub.send("a", &target, &big)).collect();
        assert_eq!(results, [(1, 0), (1, 0), (1, 0), (0, 1), (0, 1)]);
        assert!(matches!(next(&mut slow), Poll::Ready(Some(_))));
        assert_eq!(hub.send("a", &target, &big), (1, 0));
        drop(slow);
        assert_eq!(hub.send("a", &target, &big), (0, 0));
    }

    #[test]
    fn newcomers_get_the_latest_of_what_is_kept() {
        let hub = Hub::default();
        let mut early = join(&hub, "a", "map");
        assert_eq!(hub.keep("a", "map", event("players", "1")), Some((1, 0)));
        assert_eq!(hub.keep("a", "map", event("players", "2")), Some((1, 0)));
        assert_eq!(hub.keep("a", "other", event("players", "x")), Some((0, 0)));
        let mut late = join(&hub, "a", "map");
        assert_eq!(next(&mut late), Poll::Ready(Some(event("players", "2"))));
        assert_eq!(next(&mut late), Poll::Pending);
        assert_eq!(next(&mut early), Poll::Ready(Some(event("players", "1"))));
        hub.close("a", &Target::Channel("map".to_owned()));
        assert_eq!(next(&mut join(&hub, "a", "map")), Poll::Pending);
    }

    #[test]
    fn what_is_kept_has_a_limit() {
        let hub = Hub::default();
        let big = |name: &str| event(name, &"x".repeat(1_000_000));
        for name in ["1", "2", "3"] {
            assert!(hub.keep("a", "c", big(name)).is_some());
        }
        assert!(hub.keep("a", "c", big("4")).is_none());
        // The same name again takes no more room.
        assert!(hub.keep("a", "c", big("2")).is_some());
        // A newcomer gets all that was accepted, and still takes what comes after.
        let mut late = join(&hub, "a", "c");
        let channel = Target::Channel("c".to_owned());
        assert_eq!(hub.send("a", &channel, &big("5")), (1, 0));
        for name in ["1", "2", "3", "5"] {
            assert_eq!(next(&mut late), Poll::Ready(Some(big(name))));
        }
        // All channels of a plugin together have a limit too.
        for name in ["1", "2", "3"] {
            assert!(hub.keep("a", "d", big(name)).is_some());
        }
        assert!(hub.keep("a", "e", big("1")).is_some());
        assert!(hub.keep("a", "e", big("2")).is_some());
        assert!(hub.keep("a", "e", big("3")).is_none());
        assert!(hub.keep("b", "c", big("1")).is_some());
    }

    #[test]
    fn viewers_of_an_own_address_are_limited() {
        let hub = Hub::default();
        let _login = join(&hub, "a", "c");
        let own = hub.join("a", "c", Some(1)).unwrap();
        assert!(hub.join("a", "c", Some(1)).is_none());
        assert_eq!(hub.count("a", None), 2);
        assert_eq!(hub.count("a", Some(&Target::Socket(own.id))), 1);
        assert_eq!(hub.count("b", None), 0);
        hub.close_own("a");
        assert_eq!(hub.count("a", None), 1);
        assert!(hub.join("a", "c", Some(1)).is_some());
    }
}
