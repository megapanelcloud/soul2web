//! Packed files for clients that cannot read gzip: unpacked piece by piece, as fast as the client
//! takes them, so that a small file cannot fill the memory with what it unpacks to.

use std::fs::File;
use std::io::{self, Read};
use std::time::Instant;

use bytes::Bytes;
use flate2::read::MultiGzDecoder;
use tokio::sync::{Semaphore, mpsc};

use crate::logic::rate::Quiet;

/// A broken file is asked for again and again; the log hears of it now and then.
pub static BROKEN: Quiet = Quiet::new();

/// Unpacked bytes made at a time.
pub const PIECE: usize = 64 * 1024;
/// The most a file is unpacked to.
const MOST: u64 = 64 << 20;
/// Pieces unpacked at once for all clients, so that a crowd of them does not take every core
/// from the game.
static WORKING: Semaphore = Semaphore::const_new(2);

/// A packed file on its way out. It may consist of several gzip parts.
pub struct Unpacking<R = File> {
    from: MultiGzDecoder<R>,
    left: u64,
}

impl<R: Read> Unpacking<R> {
    pub fn new(packed: R) -> Unpacking<R> {
        Unpacking {
            from: MultiGzDecoder::new(packed),
            left: MOST,
        }
    }

    /// The next piece, shorter than [`PIECE`] only at the end. Blocks.
    pub fn piece(&mut self) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(PIECE);
        (&mut self.from).take(PIECE as u64).read_to_end(&mut out)?;
        self.left = self
            .left
            .checked_sub(out.len() as u64)
            .ok_or_else(|| io::Error::other("it unpacks to more than 64 MiB"))?;
        Ok(out)
    }
}

/// Sends what is left after the first piece. `name` is for the log.
pub async fn pump(mut from: Unpacking, name: String, pieces: mpsc::Sender<io::Result<Bytes>>) {
    loop {
        // Waits here while the client is behind, holding nothing but the decoder.
        let Ok(room) = pieces.reserve().await else {
            return;
        };
        let Ok(_working) = WORKING.acquire().await else {
            return;
        };
        let read = tokio::task::spawn_blocking(move || from.piece().map(|piece| (from, piece)));
        let error = match read.await {
            Ok(Ok((_, piece))) if piece.is_empty() => return,
            Ok(Ok((next, piece))) => {
                from = next;
                room.send(Ok(Bytes::from(piece)));
                continue;
            }
            Ok(Err(e)) => e,
            Err(e) => io::Error::other(e),
        };
        if BROKEN.due(Instant::now()) {
            soulshale_plugin::warn!("{name} is cut off while it is unpacked: {error}");
        }
        // The connection breaks: a cut-off body must not look complete.
        return room.send(Err(error));
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::*;

    fn packed(text: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(text).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn every_part_is_unpacked_in_pieces() {
        let mut file = packed(&vec![b'a'; PIECE]);
        file.extend(packed(b"end"));
        let mut unpacking = Unpacking::new(file.as_slice());
        assert_eq!(unpacking.piece().unwrap().len(), PIECE);
        assert_eq!(unpacking.piece().unwrap(), b"end");
        assert_eq!(unpacking.piece().unwrap(), b"");
    }

    #[test]
    fn no_more_than_the_limit_comes_out() {
        let file = packed(&vec![0; 3 * PIECE]);
        let mut unpacking = Unpacking::new(file.as_slice());
        unpacking.left = 2 * PIECE as u64;
        assert!(unpacking.piece().is_ok() && unpacking.piece().is_ok());
        assert!(unpacking.piece().is_err());
    }
}
