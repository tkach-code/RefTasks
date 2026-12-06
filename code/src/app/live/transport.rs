//! The socket to a live room: connecting, reconnecting with backoff after it drops,
//! and stopping. It knows nothing of yrs or the page. (The browser answers the
//! server's pings itself.)

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use leptos::leptos_dom::helpers::TimeoutHandle;
use leptos::prelude::set_timeout_with_handle;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{BinaryType, CloseEvent, MessageEvent, WebSocket};

use super::RoomRef;
use super::backoff::retry_delay;
use crate::shared::live::{live_path, share_live_path};

/// A message from the server: JSON room events come as text, yrs sync as bytes.
pub enum Incoming {
    Text(String),
    Binary(Vec<u8>),
}

/// What the transport tells its owner. It never holds its own state borrowed while
/// calling these, so they may call `send` or `stop`.
pub struct Events {
    pub opened: Box<dyn Fn()>,
    pub received: Box<dyn Fn(Incoming)>,
    /// The socket dropped or couldn't open; the argument counts failures in a row.
    /// A retry is already scheduled.
    pub lost: Box<dyn Fn(u32)>,
}

/// A handle to one room's socket. Cheap to clone.
#[derive(Clone)]
pub struct Transport(Rc<Inner>);

struct Inner {
    url: Option<String>,
    events: Events,
    conn: RefCell<Conn>,
}

#[derive(Default)]
struct Conn {
    socket: Option<Socket>,
    open: bool,
    failures: u32,
    stopped: bool,
    retry: Option<TimeoutHandle>,
}

struct Socket {
    ws: WebSocket,
    _on_open: Closure<dyn FnMut()>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_close: Closure<dyn FnMut(CloseEvent)>,
}

impl Socket {
    /// Detach the handlers and close; the closures can then be dropped safely.
    fn shut(&self) {
        self.ws.set_onopen(None);
        self.ws.set_onmessage(None);
        self.ws.set_onclose(None);
        let _ = self.ws.close();
    }
}

fn socket_url(room: &RoomRef) -> Option<String> {
    let location = web_sys::window()?.location();
    let scheme = if location.protocol().ok()? == "https:" {
        "wss:"
    } else {
        "ws:"
    };
    Some(format!(
        "{scheme}//{}{}",
        location.host().ok()?,
        match room {
            RoomRef::Artifact { artifact_id, .. } => live_path(*artifact_id),
            RoomRef::Share { token } => share_live_path(token),
        }
    ))
}

impl Transport {
    /// A transport for `room`, not connected yet: call `connect`.
    pub fn new(room: &RoomRef, events: Events) -> Self {
        Transport(Rc::new(Inner {
            url: socket_url(room),
            events,
            conn: RefCell::new(Conn::default()),
        }))
    }

    fn from_weak(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(Transport)
    }

    /// Open a socket, replacing any old one. Does nothing once stopped.
    pub fn connect(&self) {
        let mut conn = self.0.conn.borrow_mut();
        conn.retry = None;
        if conn.stopped {
            return;
        }
        if let Some(old) = conn.socket.take() {
            old.shut();
        }
        let Some(Ok(ws)) = self.0.url.as_deref().map(WebSocket::new) else {
            drop(conn);
            self.lost();
            return;
        };
        ws.set_binary_type(BinaryType::Arraybuffer);
        let weak = Rc::downgrade(&self.0);
        let on_open = Closure::<dyn FnMut()>::new({
            let weak = weak.clone();
            move || Transport::from_weak(&weak).map_or((), |t| t.opened())
        });
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new({
            let weak = weak.clone();
            move |event: MessageEvent| Transport::from_weak(&weak).map_or((), |t| t.received(event))
        });
        let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |_: CloseEvent| {
            Transport::from_weak(&weak).map_or((), |t| t.lost())
        });
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        conn.socket = Some(Socket {
            ws,
            _on_open: on_open,
            _on_message: on_message,
            _on_close: on_close,
        });
    }

    fn opened(&self) {
        {
            let mut conn = self.0.conn.borrow_mut();
            conn.open = true;
            conn.failures = 0;
        }
        (self.0.events.opened)();
    }

    fn received(&self, event: MessageEvent) {
        let data = event.data();
        let incoming = match data.as_string() {
            Some(text) => Incoming::Text(text),
            None => Incoming::Binary(js_sys::Uint8Array::new(&data).to_vec()),
        };
        (self.0.events.received)(incoming);
    }

    fn lost(&self) {
        let failures = {
            let mut conn = self.0.conn.borrow_mut();
            conn.open = false;
            if conn.stopped {
                return;
            }
            conn.failures += 1;
            let weak = Rc::downgrade(&self.0);
            conn.retry = set_timeout_with_handle(
                move || Transport::from_weak(&weak).map_or((), |t| t.connect()),
                retry_delay(conn.failures),
            )
            .ok();
            conn.failures
        };
        (self.0.events.lost)(failures);
    }

    /// Send now if the socket is open; otherwise the message is dropped.
    pub fn send(&self, bytes: &[u8]) {
        let conn = self.0.conn.borrow();
        if let (true, Some(socket)) = (conn.open, &conn.socket) {
            let _ = socket.ws.send_with_u8_array(bytes);
        }
    }

    /// Close for good: no more retries.
    pub fn stop(&self) {
        let mut conn = self.0.conn.borrow_mut();
        conn.stopped = true;
        conn.open = false;
        if let Some(retry) = conn.retry.take() {
            retry.clear();
        }
        if let Some(socket) = conn.socket.take() {
            socket.shut();
        }
    }
}
