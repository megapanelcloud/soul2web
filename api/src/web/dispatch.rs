//! What Soul2Web's calls do inside the plugin.

use std::sync::{Mutex, MutexGuard, PoisonError};

use soulshale_plugin::calls::{Call, Data};
use soulshale_plugin::{Ctx, Error, Mode, Result, warn};

use super::{Handlers, Piece};
use crate::again::Again;
use crate::live::{Socket, SocketEvent};
use crate::outcome::Values;
use crate::protocol::read::{bytes, field, fields, optional};
use crate::protocol::{HOST_API, HttpCall, Manifest, ReplyOrContinue, User};
use crate::request::Request;
use crate::response::Response;
use crate::serve::{self, Pending, Store};

pub(super) fn only_soul2web(call: &Call<'_>) -> Result<()> {
    if call.caller() == HOST_API {
        Ok(())
    } else {
        Err(Error::msg("only Soul2Web may call this"))
    }
}

pub(super) struct Shared<P: 'static, M: Mode<P>> {
    pub(super) manifest: Manifest,
    pub(super) handlers: Handlers<P, M>,
    pub(super) store: Mutex<Store>,
}

fn user(data: &Data) -> Result<User> {
    User::from_data(data.field("user")).ok_or_else(|| Error::msg("no user"))
}

impl<P: 'static, M: Again<P>> Shared<P, M> {
    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn describe(&self, mut this: M::This<'_>, ctx: &Ctx<'_>, _: &Data) -> Result<Data> {
        let mut manifest = self.manifest.clone();
        if let Some(address) = &self.handlers.address {
            manifest.address = address(M::again(&mut this), ctx);
        }
        if let Some(folders) = &self.handlers.folders {
            manifest.folders = folders(this, ctx);
        }
        Ok(manifest.to_data())
    }

    pub(super) fn settings(&self, this: M::This<'_>, ctx: &Ctx<'_>, data: &Data) -> Result<Data> {
        let (show, _) = self
            .handlers
            .settings
            .as_ref()
            .ok_or_else(|| Error::msg("no settings"))?;
        Ok(show(this, ctx, &user(data)?).to_data())
    }

    pub(super) fn save(&self, this: M::This<'_>, ctx: &Ctx<'_>, data: &Data) -> Result<Data> {
        let (_, save) = self
            .handlers
            .settings
            .as_ref()
            .ok_or_else(|| Error::msg("no settings"))?;
        let values = Values::from_data(data.field("values"));
        Ok(save(this, ctx, &user(data)?, &values)?.to_data())
    }

    fn respond(&self, response: Response) -> Data {
        ReplyOrContinue::Reply(self.store().reply(response)).to_data()
    }

    pub(super) fn http(&self, this: M::This<'_>, ctx: &Ctx<'_>, data: &Data) -> Result<Data> {
        let call = HttpCall::from_data(data);
        let id = call.head.id;
        self.store().begin(id);
        let upload = self
            .handlers
            .uploads
            .iter()
            .position(|(prefix, _)| call.head.path.starts_with(prefix));
        let pending = Pending {
            request: Request::new(call.head, Vec::new()),
            upload,
        };
        self.take(this, ctx, id, pending, &call.body, call.more)
    }

    pub(super) fn body(&self, this: M::This<'_>, ctx: &Ctx<'_>, data: &Data) -> Result<Data> {
        let id = field::<i64>(data, "id").cast_unsigned();
        let pending = self.store().pending.remove(&id);
        let pending = pending.ok_or_else(|| Error::msg("this upload is not known"))?;
        let piece = bytes(data, "data");
        self.take(this, ctx, id, pending, &piece, field(data, "more"))
    }

    /// Takes a piece of a request's body and answers once it is complete.
    fn take(
        &self,
        mut this: M::This<'_>,
        ctx: &Ctx<'_>,
        id: u64,
        mut pending: Pending,
        piece: &[u8],
        more: bool,
    ) -> Result<Data> {
        if let Some(upload) = pending.upload {
            let Some((_, handler)) = self.handlers.uploads.get(upload) else {
                return Ok(self.respond(Response::not_found()));
            };
            let part = if more {
                Piece::Data(piece)
            } else {
                Piece::Last(piece)
            };
            let response = match handler(M::again(&mut this), ctx, &pending.request, part) {
                Ok(response) => response,
                Err(e) => {
                    // What was stored of it has to go; this error is the one to report.
                    self.abort(this, ctx, &pending);
                    return Err(e);
                }
            };
            return Ok(match response {
                Some(response) => self.respond(response),
                None if more => {
                    self.wait(this, ctx, id, pending);
                    ReplyOrContinue::Continue.to_data()
                }
                None => self.respond(Response::new(204)),
            });
        }
        let most = match self.manifest.max_body {
            0 => 1 << 20,
            n => n,
        };
        pending.request.body.extend_from_slice(piece);
        if pending.request.body.len() as u64 > most {
            return Ok(self.respond(Response::new(413)));
        }
        if more {
            self.wait(this, ctx, id, pending);
            return Ok(ReplyOrContinue::Continue.to_data());
        }
        let request = pending.request;
        let response = match serve::file(&self.handlers.files, &request) {
            Some(file) => file,
            None => match &self.handlers.http {
                Some(handler) => handler(this, ctx, &request)?,
                None => Response::not_found(),
            },
        };
        let range = request
            .header("range")
            .filter(|_| request.method() == "GET");
        Ok(self.respond(response.ranged(range)))
    }

    /// Keeps an upload for its next piece, unless it was closed meanwhile; one that had to make
    /// room is aborted.
    fn wait(&self, this: M::This<'_>, ctx: &Ctx<'_>, id: u64, pending: Pending) {
        let given_up = self.store().wait(id, pending);
        if let Some(given_up) = given_up {
            self.abort(this, ctx, &given_up);
        }
    }

    /// Tells a streamed upload's handler that it will not be finished.
    fn abort(&self, this: M::This<'_>, ctx: &Ctx<'_>, pending: &Pending) {
        let handler = pending.upload.and_then(|i| self.handlers.uploads.get(i));
        if let Some((_, handler)) = handler
            && let Err(e) = handler(this, ctx, &pending.request, Piece::Aborted)
        {
            warn!("an aborted upload cannot be removed: {e}");
        }
    }

    pub(super) fn read(&self, _: M::This<'_>, _: &Ctx<'_>, data: &Data) -> Result<Data> {
        let stream = field::<i64>(data, "stream").cast_unsigned();
        let (piece, more) = self
            .store()
            .read(stream)
            .map_err(|e| Error::msg(e.to_string()))?;
        Ok(fields([
            ("data", Data::Bytes(piece)),
            ("more", Data::from(more)),
        ]))
    }

    pub(super) fn closed(&self, this: M::This<'_>, ctx: &Ctx<'_>, data: &Data) -> Result<Data> {
        let pending = {
            let mut store = self.store();
            store.drop_stream(field::<i64>(data, "stream").cast_unsigned());
            optional::<i64>(data, "id").and_then(|id| store.close(id.cast_unsigned()))
        };
        if let Some(pending) = pending {
            self.abort(this, ctx, &pending);
        }
        Ok(fields([]))
    }

    pub(super) fn socket(&self, this: M::This<'_>, ctx: &Ctx<'_>, data: &Data) -> Result<Data> {
        let Some(handler) = &self.handlers.socket else {
            return Ok(fields([]));
        };
        let socket = Socket {
            id: field::<i64>(data, "socket").cast_unsigned(),
            channel: field(data, "channel"),
            user: User::from_data(data.field("user")),
        };
        let text: String = field(data, "text");
        let payload = bytes(data, "data");
        let event = match field::<String>(data, "event").as_str() {
            "open" => SocketEvent::Open,
            "close" => SocketEvent::Close,
            _ if data.field("data").is_some() => SocketEvent::Binary(&payload),
            _ => SocketEvent::Text(&text),
        };
        handler(this, ctx, &socket, event)?;
        Ok(fields([]))
    }
}
