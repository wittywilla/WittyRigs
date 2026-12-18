// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a route answers when it refuses. The body is the host's problem document with, as in 0.9,
//! an `error` field holding the same words, so a page that reads either finds the message. No
//! message names an address, a path or a key.

use serde_json::{Value, json};
use witty::{
    Problem,
    web::{IntoResponse, Response},
};

/// A refusal: a status, the words a person reads, and sometimes a header or a flag for the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    /// The HTTP status.
    pub status: u16,
    /// What is shown to the person.
    pub message: String,
    /// One more field for the page, such as `needPair`.
    pub flag: Option<&'static str>,
    /// A problem with a code, a title and a fix of its own, where the status alone says too little.
    pub named: Option<Named>,
}

/// The code, title and fix of a refusal that has its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named {
    /// The problem's code.
    pub code: &'static str,
    /// Its title.
    pub title: &'static str,
    /// What can be done about it.
    pub fix: &'static str,
}

impl Fail {
    /// A refusal with a status and its message.
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self { status, message: message.into(), flag: None, named: None }
    }

    /// Playing in the page needs the UDP port the host grants, and this server doesn't grant it.
    pub fn udp_not_granted() -> Self {
        Self {
            named: Some(Named {
                code: "udp-not-granted",
                title: "Playing in the page isn't allowed on this server",
                fix: "The server's owner can allow it in the module's permissions.",
            }),
            ..Self::new(409, "It needs UDP port 46800 (46801 for game rigs).")
        }
    }

    /// Adds a `true` field to the answer.
    pub fn with_flag(mut self, flag: &'static str) -> Self {
        self.flag = Some(flag);
        self
    }

    /// The problem it stands for.
    pub fn problem(&self) -> Problem {
        if let Some(n) = self.named {
            return Problem::new(self.status, n.code, n.title, self.message.clone()).fix(n.fix);
        }
        let title = match self.status {
            400 => "That can't be done as asked",
            401 => "Sign in first",
            403 => "Not allowed",
            404 => "Not found",
            409 => "That can't be done now",
            502 => "The PC didn't do it",
            503 => "Not available",
            _ => "That didn't work",
        };
        Problem::new(self.status, &format!("WR{}", self.status), title, self.message.clone())
    }

    /// The body as it is written.
    pub fn body(&self) -> Value {
        let mut v = serde_json::to_value(self.problem()).unwrap_or_else(|_| json!({}));
        if let Some(o) = v.as_object_mut() {
            o.insert("error".into(), json!(self.message));
            if let Some(f) = self.flag {
                o.insert(f.into(), json!(true));
            }
        }
        v
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.status)
    }
}

impl std::error::Error for Fail {}

/// The server said no or couldn't, which a person is told in one sentence (the details are the
/// server's to log).
impl From<Problem> for Fail {
    fn from(p: Problem) -> Self {
        match p.status {
            404 => Fail::new(404, "not found"),
            403 => Fail::new(403, "The server doesn't let WittyRigs do that."),
            _ => Fail::new(502, "The server couldn't be asked just now. Try again in a moment."),
        }
    }
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        use witty::web::header::{CACHE_CONTROL, CONTENT_TYPE};
        let status = witty::web::StatusCode::from_u16(self.status).unwrap_or(witty::web::StatusCode::INTERNAL_SERVER_ERROR);
        let mut r = (status, serde_json::to_vec(&self.body()).unwrap_or_default()).into_response();
        let h = r.headers_mut();
        h.insert(CONTENT_TYPE, "application/problem+json".parse().expect("a header value"));
        h.insert(CACHE_CONTROL, "no-store".parse().expect("a header value"));
        r
    }
}

/// Most things that can fail here do so with a [`Fail`].
pub type Res<T> = Result<T, Fail>;
