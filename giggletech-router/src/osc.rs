use async_std::net::{ToSocketAddrs, UdpSocket};
use async_std::stream::Stream;
use futures_lite::ready;
use rosc::OscPacket;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use crate::error::Error;
use crate::prelude::IntoOscPacket;
use crate::udp::UdpSocketStream;

/// A UDP socket to send and receive OSC messages.
#[derive(Debug)]
pub struct OscSocket {
    socket: UdpSocketStream,
}

impl OscSocket {
    /// Creates a new OSC socket from a [`async_std::net::UdpSocket`].
    pub fn new(socket: UdpSocket) -> Self {
        let socket = UdpSocketStream::new(socket);
        Self { socket }
    }

    /// Creates an OSC socket from the given address.
    ///
    /// Binding with a port number of 0 will request that the OS assigns a port to this socket.
    /// The port allocated can be queried via [`local_addr`] method.
    ///
    /// [`local_addr`]: #method.local_addr
    pub async fn bind<A: ToSocketAddrs>(addr: A) -> Result<Self, Error> {
        let socket = UdpSocket::bind(addr).await?;
        Ok(Self::new(socket))
    }

    /// Connects the UDP socket to a remote address.
    ///
    /// When connected, only messages from this address will be received and the [`send`] method
    /// will use the specified address for sending.
    ///
    /// [`send`]: #method.send
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> async_osc::Result<()> { async_std::task::block_on(async {
    /// #
    /// use async_osc::{prelude::*, OscSocket, OscMessage};
    ///
    /// let socket = OscSocket::bind("127.0.0.1:0").await?;
    /// socket.connect("127.0.0.1:8080").await?;
    /// #
    /// # Ok(()) }) }
    /// ```
    pub async fn connect<A: ToSocketAddrs>(&self, addrs: A) -> Result<(), Error> {
        self.socket().connect(addrs).await?;
        Ok(())
    }

    /// Sends an OSC packet on the socket to the given address.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> async_osc::Result<()> { async_std::task::block_on(async {
    /// #
    /// use async_osc::{prelude::*, OscSocket, OscMessage};
    ///
    /// let socket = OscSocket::bind("127.0.0.1:0").await?;
    /// let addr = "127.0.0.1:5010";
    /// let message = OscMessage::new("/volume", (0.8,));
    /// socket.send_to(message, &addr).await?;
    /// #
    /// # Ok(()) }) }
    /// ```
    pub async fn send_to<A: ToSocketAddrs, P: IntoOscPacket>(
        &self,
        packet: P,
        addrs: A,
    ) -> Result<(), Error> {
        let buf = rosc::encoder::encode(&packet.into_osc_packet())?;
        let n = self.socket().send_to(&buf[..], addrs).await?;
        check_len(&buf[..], n)
    }

    /// Sends a packet on the socket to the remote address to which it is connected.
    ///
    /// The [`connect`] method will connect this socket to a remote address.
    /// This method will fail if the socket is not connected.
    ///
    /// [`connect`]: #method.connect
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> async_osc::Result<()> { async_std::task::block_on(async {
    /// #
    /// use async_osc::{prelude::*, OscSocket, OscMessage};
    ///
    /// let socket = OscSocket::bind("127.0.0.1:34254").await?;
    /// socket.connect("127.0.0.1:8080").await?;
    /// socket.send(("/volume", (1.0f32,))).await?;
    /// #
    /// # Ok(()) }) }
    /// ```
    pub async fn send<P: IntoOscPacket>(&self, packet: P) -> Result<(), Error> {
        let buf = rosc::encoder::encode(&packet.into_osc_packet())?;
        let n = self.socket().send(&buf[..]).await?;
        check_len(&buf[..], n)
    }

    /// Create a standalone sender for this socket.
    ///
    /// The sender can be moved to other threads or tasks.
    pub fn sender(&self) -> OscSender {
        OscSender::new(self.socket.clone_inner())
    }

    /// Get a reference to the underling [`UdpSocket`].
    pub fn socket(&self) -> &UdpSocket {
        self.socket.get_ref()
    }

    /// Returns the local address that this socket is bound to.
    ///
    /// This can be useful, for example, when binding to port 0 to figure out which port was
    /// actually bound.
    pub fn local_addr(&self) -> Result<SocketAddr, Error> {
        let addr = self.socket().local_addr()?;
        Ok(addr)
    }
}

impl Stream for OscSocket {
    type Item = Result<(OscPacket, SocketAddr), Error>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let packet = ready!(Pin::new(&mut self.socket).poll_next(cx));
        let message = match packet {
            None => None,
            Some(packet) => Some(match packet {
                Err(err) => Err(err.into()),
                Ok((buf, _)) if !bounded_packet(&buf) => Err(Error::InvalidPacket),
                Ok((buf, peer_addr)) => rosc::decoder::decode(&buf[..])
                    .map_err(|e| e.into())
                    .map(|p| (p, peer_addr)),
            }),
        };
        Poll::Ready(message)
    }
}

/// A sender to send messages over an OSC socket.
///
/// See [`OscSocket::sender`].
#[derive(Clone, Debug)]
pub struct OscSender {
    socket: Arc<UdpSocket>,
}

impl OscSender {
    fn new(socket: Arc<UdpSocket>) -> Self {
        Self { socket }
    }

    /// Sends an OSC packet on the socket to the given address.
    ///
    /// See [`OscSocket::send_to`].
    pub async fn send_to<A: ToSocketAddrs, P: IntoOscPacket>(
        &self,
        packet: P,
        addrs: A,
    ) -> Result<(), Error> {
        let buf = rosc::encoder::encode(&packet.into_osc_packet())?;
        let n = self.socket().send_to(&buf[..], addrs).await?;
        check_len(&buf[..], n)
    }

    /// Sends an OSC packet on the connected socket.
    ///
    /// See [`OscSocket::send`].
    pub async fn send<P: IntoOscPacket>(&self, packet: P) -> Result<(), Error> {
        let buf = rosc::encoder::encode(&packet.into_osc_packet())?;
        let n = self.socket().send(&buf[..]).await?;
        check_len(&buf[..], n)
    }

    /// Get a reference to the underling [`UdpSocket`].
    pub fn socket(&self) -> &UdpSocket {
        &*self.socket
    }
}

fn check_len(buf: &[u8], len: usize) -> Result<(), Error> {
    if len != buf.len() {
        Err(io::Error::new(io::ErrorKind::Interrupted, "UDP packet not fully sent").into())
    } else {
        Ok(())
    }
}

// Check bundle framing before rosc's recursive decoder. Limits apply to the entire datagram.
fn bounded_packet(bytes: &[u8]) -> bool {
    let mut pending = vec![(bytes, 0usize)];
    let mut count = 0;
    while let Some((packet, depth)) = pending.pop() {
        count += 1;
        if depth > 16 || count > 256 || packet.is_empty() { return false; }
        if packet[0] == b'/' && !bounded_message(packet) { return false; }
        if packet.starts_with(b"#bundle\0") {
            if packet.len() < 16 { return false; }
            let mut offset = 16;
            while offset < packet.len() {
                if offset + 4 > packet.len() { return false; }
                let n = u32::from_be_bytes([packet[offset],packet[offset+1],packet[offset+2],packet[offset+3]]) as usize;
                offset += 4;
                if n == 0 || n > packet.len() - offset || pending.len() >= 256 { return false; }
                pending.push((&packet[offset..offset+n], depth + 1));
                offset += n;
            }
        }
    }
    true
}

#[cfg(test)]
mod bounds_tests {
    use super::*;
    #[test]
    fn bounds_recursive_decoder_and_bad_lengths() {
        let mut p = rosc::encoder::encode(&rosc::OscPacket::Message(rosc::OscMessage { addr: "/test".into(), args: vec![rosc::OscType::Float(0.5)] })).unwrap();
        assert!(bounded_packet(&p));
        for _ in 0..17 {
            let mut outer = b"#bundle\0\0\0\0\0\0\0\0\x01".to_vec();
            outer.extend_from_slice(&(p.len() as u32).to_be_bytes()); outer.extend(p); p = outer;
        }
        assert!(!bounded_packet(&p));
        assert!(!bounded_packet(b"#bundle\0"));
    }
}

// Validate blob lengths and array nesting before rosc allocates from untrusted lengths.
fn bounded_message(packet: &[u8]) -> bool {
    fn string_end(p: &[u8], offset: usize) -> Option<usize> {
        let n = p.get(offset..)?.iter().position(|b| *b == 0)?;
        let end = offset + ((n + 4) & !3);
        if end <= p.len() { Some(end) } else { None }
    }
    let Some(tags_start) = string_end(packet, 0) else { return false; };
    let Some(mut offset) = string_end(packet, tags_start) else { return false; };
    let mut depth = 0usize;
    for tag in packet[tags_start..offset].iter().copied().take_while(|b| *b != 0) {
        match tag {
            b',' | b'T' | b'F' | b'N' | b'I' => {},
            b'[' => { depth += 1; if depth > 16 { return false; } },
            b']' => { if depth == 0 { return false; } depth -= 1; },
            b'i' | b'f' | b'c' | b'r' | b'm' => offset += 4,
            b'h' | b'd' | b't' => offset += 8,
            b's' | b'S' => { let Some(end) = string_end(packet, offset) else { return false; }; offset = end; },
            b'b' => {
                let Some(len) = packet.get(offset..offset+4) else { return false; };
                let n = u32::from_be_bytes([len[0],len[1],len[2],len[3]]) as usize;
                if n > packet.len() { return false; }
                offset += 4 + ((n + 3) & !3);
            },
            _ => return false,
        }
        if offset > packet.len() { return false; }
    }
    depth == 0
}
