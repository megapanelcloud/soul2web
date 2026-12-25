//! A streamed answer the plugin holds open for us. Whoever drops it without taking it over has
//! the plugin told, on whatever way the answer got lost: the browser went away, the answer came
//! after its deadline, or nobody asked for the rest.

type Close = Box<dyn FnOnce(u64) + Send>;

#[derive(Default)]
pub struct Unread(Option<(u64, Close)>);

impl Unread {
    pub fn new(stream: u64, close: impl FnOnce(u64) + Send + 'static) -> Unread {
        Unread(Some((stream, Box::new(close))))
    }

    /// The reader takes over: from now on it closes the stream.
    pub fn take(&mut self) {
        self.0 = None;
    }
}

impl Drop for Unread {
    fn drop(&mut self) {
        if let Some((stream, close)) = self.0.take() {
            close(stream);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn a_stream_nobody_takes_is_closed() {
        let (closed, ends) = mpsc::channel();
        let close = move |stream| closed.send(stream).unwrap();
        let mut taken = Unread::new(1, close.clone());
        taken.take();
        drop(taken);
        drop(Unread::new(2, close.clone()));
        drop(Unread::default());
        drop(close);
        assert_eq!(ends.iter().collect::<Vec<_>>(), [2]);
    }

    /// The answer of a call that arrives after its caller gave up.
    #[test]
    fn a_late_answer_closes_its_stream() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_time()
            .build()
            .unwrap();
        let (closed, ends) = mpsc::channel();
        runtime.block_on(async {
            let call = tokio::task::spawn_blocking(move || {
                std::thread::sleep(std::time::Duration::from_millis(50));
                Unread::new(7, move |stream| closed.send(stream).unwrap())
            });
            let late = tokio::time::timeout(std::time::Duration::from_millis(5), call).await;
            assert!(late.is_err());
        });
        assert_eq!(ends.recv_timeout(std::time::Duration::from_secs(5)), Ok(7));
    }
}
