//! Requests and answers of `http`, `body` and `socket`.

use soulshale_plugin::calls::Data;
use soulshale_plugin::{OfflinePlayer, Player, Uuid};

use super::read::{bytes, field, fields, from_pairs, optional, pairs};

/// Who is logged in.
#[derive(Clone, Debug)]
pub struct User {
    /// The player, or `None` for the server's console.
    pub uuid: Option<Uuid>,
    pub name: String,
}

impl PartialEq for User {
    fn eq(&self, other: &User) -> bool {
        self.uuid.map(Uuid::to_u128) == other.uuid.map(Uuid::to_u128) && self.name == other.name
    }
}

impl Eq for User {}

impl User {
    pub fn console() -> User {
        User {
            uuid: None,
            name: "Console".to_owned(),
        }
    }

    pub fn is_console(&self) -> bool {
        self.uuid.is_none()
    }

    /// Whether the user has a permission node; the console has every one. For a player who is
    /// not in the game it is `false`: the server does not know their rights then, and would
    /// answer an operator with yes.
    pub fn has_permission(&self, node: &str) -> bool {
        match self.uuid {
            Some(uuid) => {
                matches!(OfflinePlayer::of(uuid).online(), Ok(Some(_)))
                    && Player::new(uuid).has_permission(node).unwrap_or(false)
            }
            None => true,
        }
    }

    pub fn to_data(user: Option<&User>) -> Data {
        user.map_or(Data::Null, |user| {
            fields([
                ("uuid", Data::from(user.uuid)),
                ("name", Data::from(&user.name)),
            ])
        })
    }

    pub fn from_data(data: Option<&Data>) -> Option<User> {
        let data = data.filter(|d| matches!(d, Data::Fields(_)))?;
        Some(User {
            uuid: optional::<Uuid>(data, "uuid"),
            name: field(data, "name"),
        })
    }
}

/// The head of a request, without its body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Head {
    /// The number of this request; `body` refers to it.
    pub id: u64,
    pub method: String,
    /// Below `/p/<plugin>`, decoded, starting with `/`.
    pub path: String,
    /// After `?`, as sent.
    pub query: String,
    /// Names in lower case. Soul2Web's own cookie is not in it.
    pub headers: Vec<(String, String)>,
    pub user: Option<User>,
    /// The client's IP address.
    pub remote: String,
    /// What the browser's URL has before `path` (`/p/shop`, or `/web/p/shop` behind a sub-path).
    pub base: String,
    /// It came to the plugin's own address, where nobody is logged in.
    pub own_address: bool,
}

/// `http`: the head and the first piece of the body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpCall {
    pub head: Head,
    pub body: Vec<u8>,
    /// More pieces follow with `body`.
    pub more: bool,
}

impl HttpCall {
    pub fn to_data(&self) -> Data {
        let head = &self.head;
        fields([
            ("id", Data::Int(head.id.cast_signed())),
            ("method", Data::from(&head.method)),
            ("path", Data::from(&head.path)),
            ("query", Data::from(&head.query)),
            ("headers", from_pairs(&head.headers)),
            ("user", User::to_data(head.user.as_ref())),
            ("remote", Data::from(&head.remote)),
            ("base", Data::from(&head.base)),
            ("own_address", Data::from(head.own_address)),
            ("body", Data::bytes(self.body.clone())),
            ("more", Data::from(self.more)),
        ])
    }

    pub fn from_data(data: &Data) -> HttpCall {
        HttpCall {
            head: Head {
                id: field::<i64>(data, "id").cast_unsigned(),
                method: field(data, "method"),
                path: field(data, "path"),
                query: field(data, "query"),
                headers: pairs(data, "headers"),
                user: User::from_data(data.field("user")),
                remote: field(data, "remote"),
                base: field(data, "base"),
                own_address: field(data, "own_address"),
            },
            body: bytes(data, "body"),
            more: field(data, "more"),
        }
    }
}

/// How a live connection talks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelKind {
    /// Server-sent events.
    Events,
    WebSocket,
    /// A chunked answer the plugin writes to.
    Chunks,
}

/// A connection that stays open and gets what is sent to `name`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    pub kind: ChannelKind,
    pub name: String,
}

/// An answer to a request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// The body, or its beginning.
    pub body: Vec<u8>,
    /// More of the body is fetched with `read`.
    pub stream: Option<u64>,
    pub channel: Option<Channel>,
}

/// What `http` and `body` answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplyOrContinue {
    /// Send the next piece of the request's body.
    Continue,
    Reply(Reply),
}

impl ReplyOrContinue {
    pub fn to_data(&self) -> Data {
        let reply = match self {
            ReplyOrContinue::Continue => return fields([("continue", Data::from(true))]),
            ReplyOrContinue::Reply(reply) => reply,
        };
        let channel = reply.channel.as_ref().map_or(Data::Null, |channel| {
            let kind = match channel.kind {
                ChannelKind::Events => "events",
                ChannelKind::WebSocket => "websocket",
                ChannelKind::Chunks => "chunks",
            };
            fields([
                ("kind", Data::from(kind)),
                ("name", Data::from(&channel.name)),
            ])
        });
        fields([
            ("status", Data::from(reply.status)),
            ("headers", from_pairs(&reply.headers)),
            ("body", Data::bytes(reply.body.clone())),
            ("stream", Data::from(reply.stream.map(u64::cast_signed))),
            ("channel", channel),
        ])
    }

    pub fn from_data(data: &Data) -> ReplyOrContinue {
        if field(data, "continue") {
            return ReplyOrContinue::Continue;
        }
        let channel = data.field("channel").and_then(|c| {
            let kind = match field::<String>(c, "kind").as_str() {
                "events" => ChannelKind::Events,
                "websocket" => ChannelKind::WebSocket,
                "chunks" => ChannelKind::Chunks,
                _ => return None,
            };
            let name = field(c, "name");
            Some(Channel { kind, name })
        });
        ReplyOrContinue::Reply(Reply {
            status: optional::<u16>(data, "status").unwrap_or(200),
            headers: pairs(data, "headers"),
            body: bytes(data, "body"),
            stream: optional::<i64>(data, "stream").map(i64::cast_unsigned),
            channel,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_and_its_answer_survive_the_wire() {
        let call = HttpCall {
            head: Head {
                id: 7,
                method: "PUT".to_owned(),
                path: "/a b".to_owned(),
                headers: vec![("x-a".to_owned(), "1".to_owned())],
                user: Some(User {
                    uuid: Some(Uuid::from_u128(5)),
                    name: "Steve".to_owned(),
                }),
                ..Head::default()
            },
            body: vec![0, 255],
            more: true,
        };
        let bytes = call.to_data().encode().unwrap();
        let back = HttpCall::from_data(&Data::decode(&bytes).unwrap());
        assert_eq!(back.head.user.as_ref().unwrap().name, "Steve");
        assert_eq!((back.head.path.as_str(), back.body), ("/a b", vec![0, 255]));
        let reply = ReplyOrContinue::Reply(Reply {
            status: 201,
            stream: Some(3),
            channel: Some(Channel {
                kind: ChannelKind::Events,
                name: "tiles".to_owned(),
            }),
            ..Reply::default()
        });
        assert_eq!(ReplyOrContinue::from_data(&reply.to_data()), reply);
        let next = ReplyOrContinue::Continue;
        assert_eq!(ReplyOrContinue::from_data(&next.to_data()), next);
    }
}
