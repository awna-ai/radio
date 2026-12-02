//! TLS without a read buffer held by an idle member.
use rustls::{
    server::{ServerConnectionData, UnbufferedServerConnection},
    unbuffered::{ConnectionState, EncodeError, EncryptError, WriteTraffic},
};
use std::{
    cell::RefCell,
    future::poll_fn,
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, ready},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
};

const MAX_RECORD: usize = 16 * 1024 + 256 + 5;
const MAX_INCOMING: usize = 64 * 1024 + MAX_RECORD;
const MAX_PENDING_WRITE: usize = 64 * 1024;
thread_local! {
    // WebSocket reads hold their own scratch while calling into TLS.
    static SCRATCH: RefCell<Box<[u8; MAX_RECORD]>> = RefCell::new(Box::new([0; MAX_RECORD]));
}

pub(crate) struct TlsStream {
    socket: TcpStream,
    state: Session,
}

struct Session {
    tls: UnbufferedServerConnection,
    incoming: Vec<u8>,
    plain: Vec<u8>,
    offset: usize,
    outgoing: Vec<u8>,
    written: usize,
    handshake_done: bool,
    peer_closed: bool,
    close_queued: bool,
    failed: bool,
}

#[derive(Clone, Copy)]
enum Operation<'a> {
    Handshake,
    Read,
    Write(&'a [u8]),
    Close,
}

#[derive(Debug, PartialEq)]
enum Step {
    Continue,
    Read,
    Transmit,
    Done,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "TLS is not usable")
}

fn encrypt(
    outgoing: &mut Vec<u8>,
    traffic: &mut WriteTraffic<'_, ServerConnectionData>,
    data: Option<&[u8]>,
) -> io::Result<()> {
    let start = outgoing.len();
    loop {
        let result = match data {
            Some(data) => traffic.encrypt(data, &mut outgoing[start..]),
            None => traffic.queue_close_notify(&mut outgoing[start..]),
        };
        match result {
            Ok(n) if n > 0 => {
                outgoing.truncate(start + n);
                return Ok(());
            }
            Err(EncryptError::InsufficientSize(size))
                if size.required_size > outgoing.len() - start =>
            {
                outgoing.reserve_exact(size.required_size - (outgoing.len() - start));
                outgoing.resize(start + size.required_size, 0);
            }
            _ => return Err(invalid()),
        }
    }
}

impl Session {
    fn new(config: Arc<rustls::ServerConfig>) -> io::Result<Self> {
        Ok(Self {
            tls: UnbufferedServerConnection::new(config).map_err(|_| invalid())?,
            incoming: Vec::new(),
            plain: Vec::new(),
            offset: 0,
            outgoing: Vec::new(),
            written: 0,
            handshake_done: false,
            peer_closed: false,
            close_queued: false,
            failed: false,
        })
    }

    fn check(&self) -> io::Result<()> {
        if self.failed { Err(invalid()) } else { Ok(()) }
    }

    fn append(&mut self, data: &[u8]) -> io::Result<()> {
        self.check()?;
        if data.len() >= MAX_INCOMING - self.incoming.len() {
            self.failed = true;
            return Err(invalid());
        }
        self.incoming.reserve(data.len());
        self.incoming.extend_from_slice(data);
        Ok(())
    }

    fn copy_plain(&mut self, buf: &mut ReadBuf<'_>) {
        let n = buf.remaining().min(self.plain.len() - self.offset);
        buf.put_slice(&self.plain[self.offset..self.offset + n]);
        self.offset += n;
        if self.offset == self.plain.len() {
            self.plain = Vec::new();
            self.offset = 0;
        }
    }

    // Handle the borrowed state before discarding anything from its input.
    fn process(
        &mut self,
        input: &mut [u8],
        buf: &mut ReadBuf<'_>,
        operation: Operation<'_>,
    ) -> io::Result<(usize, Step)> {
        self.check()?;
        let status = self.tls.process_tls_records(input);
        let mut discard = status.discard;
        let mut step = match status.state.map_err(|_| invalid())? {
            ConnectionState::ReadTraffic(mut traffic) => {
                while let Some(record) = traffic.next_record() {
                    let record = record.map_err(|_| invalid())?;
                    discard += record.discard;
                    let n = buf.remaining().min(record.payload.len());
                    buf.put_slice(&record.payload[..n]);
                    let rest = &record.payload[n..];
                    self.plain.reserve_exact(rest.len());
                    self.plain.extend_from_slice(rest);
                }
                Step::Continue
            }
            ConnectionState::EncodeTlsData(mut encode) => {
                let start = self.outgoing.len();
                loop {
                    match encode.encode(&mut self.outgoing[start..]) {
                        Ok(n) if n > 0 => {
                            self.outgoing.truncate(start + n);
                            break;
                        }
                        Err(EncodeError::InsufficientSize(size))
                            if size.required_size > self.outgoing.len() - start =>
                        {
                            self.outgoing
                                .reserve_exact(size.required_size - (self.outgoing.len() - start));
                            self.outgoing.resize(start + size.required_size, 0);
                        }
                        _ => return Err(invalid()),
                    }
                }
                Step::Continue
            }
            ConnectionState::TransmitTlsData(transmit) => {
                if self.outgoing.is_empty() {
                    transmit.done();
                    Step::Continue
                } else {
                    Step::Transmit
                }
            }
            ConnectionState::WriteTraffic(mut traffic) => match operation {
                Operation::Handshake => Step::Done,
                Operation::Read => Step::Read,
                Operation::Write(data) => {
                    encrypt(&mut self.outgoing, &mut traffic, Some(data))?;
                    Step::Done
                }
                Operation::Close => {
                    encrypt(&mut self.outgoing, &mut traffic, None)?;
                    self.close_queued = true;
                    Step::Done
                }
            },
            ConnectionState::BlockedHandshake if !self.handshake_done => Step::Read,
            ConnectionState::Closed => {
                if !self.handshake_done || !matches!(operation, Operation::Read | Operation::Close)
                {
                    return Err(invalid());
                }
                self.peer_closed = true;
                Step::Done
            }
            ConnectionState::PeerClosed => {
                if !self.handshake_done {
                    return Err(invalid());
                }
                self.peer_closed = true;
                match operation {
                    Operation::Read => Step::Done,
                    Operation::Close if self.close_queued => Step::Done,
                    _ => Step::Continue,
                }
            }
            _ => return Err(invalid()),
        };
        self.handshake_done = !self.tls.is_handshaking();
        if matches!(operation, Operation::Handshake) && step == Step::Done && !self.handshake_done {
            step = Step::Read;
        }
        if discard > input.len() {
            return Err(invalid());
        }
        Ok((discard, step))
    }

    fn process_all(
        &mut self,
        input: &mut [u8],
        buf: &mut ReadBuf<'_>,
        operation: Operation<'_>,
    ) -> io::Result<(usize, Step)> {
        let filled = buf.filled().len();
        let mut consumed = 0;
        loop {
            let (discard, step) = self.process(&mut input[consumed..], buf, operation)?;
            consumed += discard;
            let delivered = matches!(operation, Operation::Read) && buf.filled().len() > filled;
            if step != Step::Continue {
                return Ok((consumed, if delivered { Step::Done } else { step }));
            }
            // Consume complete records until the caller is full or rustls needs more input.
            if delivered && buf.remaining() == 0 {
                return Ok((consumed, Step::Done));
            }
        }
    }

    fn process_incoming(&mut self, buf: &mut ReadBuf<'_>, op: Operation<'_>) -> io::Result<Step> {
        let mut input = std::mem::take(&mut self.incoming);
        let result = self.process_all(&mut input, buf, op);
        if let Ok((discard, _)) = &result {
            input.drain(..*discard);
        }
        self.incoming = if input.is_empty() {
            Vec::new()
        } else {
            input.into_boxed_slice().into_vec()
        };
        if result.is_err() {
            self.failed = true;
        }
        result.map(|(_, step)| step)
    }
}

impl TlsStream {
    #[cfg(test)]
    fn held(&self) -> usize {
        self.state.incoming.capacity()
            + self.state.plain.capacity()
            + self.state.outgoing.capacity()
    }

    fn fail<T>(&mut self, error: io::Error) -> Poll<io::Result<T>> {
        self.state.failed = true;
        Poll::Ready(Err(error))
    }

    fn drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.drain_with(|socket, bytes| Pin::new(socket).poll_write(cx, bytes))
    }

    fn try_drain(&mut self) -> Poll<io::Result<()>> {
        self.drain_with(|socket, bytes| match socket.try_write(bytes) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Poll::Pending,
            result => Poll::Ready(result),
        })
    }

    fn drain_with(
        &mut self,
        mut write: impl FnMut(&mut TcpStream, &[u8]) -> Poll<io::Result<usize>>,
    ) -> Poll<io::Result<()>> {
        while self.state.written < self.state.outgoing.len() {
            let n = match write(&mut self.socket, &self.state.outgoing[self.state.written..]) {
                Poll::Pending => {
                    if self.state.written > 0 {
                        self.state.outgoing.drain(..self.state.written);
                        self.state.outgoing.shrink_to_fit();
                        self.state.written = 0;
                    }
                    return Poll::Pending;
                }
                Poll::Ready(result) => result?,
            };
            if n == 0 {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "the connection is closed",
                )));
            }
            self.state.written += n;
        }
        self.state.outgoing = Vec::new();
        self.state.written = 0;
        Poll::Ready(Ok(()))
    }

    fn read_more(
        &mut self,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
        op: Operation<'_>,
    ) -> Poll<io::Result<Step>> {
        SCRATCH.with(|scratch| {
            let mut scratch = scratch.borrow_mut();
            let room = MAX_INCOMING - self.state.incoming.len();
            if room == 0 {
                return Poll::Ready(Err(invalid()));
            }
            let mut read = ReadBuf::new(&mut scratch[..MAX_RECORD.min(room)]);
            ready!(Pin::new(&mut self.socket).poll_read(cx, &mut read))?;
            let n = read.filled().len();
            if n == 0 {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the connection ended without closing TLS",
                )));
            }
            if self.state.incoming.is_empty() {
                let (discard, step) = self.state.process_all(read.filled_mut(), buf, op)?;
                let tail = &read.filled()[discard..];
                self.state.append(tail)?;
                Poll::Ready(Ok(step))
            } else {
                self.state.append(read.filled())?;
                Poll::Ready(self.state.process_incoming(buf, op))
            }
        })
    }

    fn drive(
        &mut self,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
        op: Operation<'_>,
    ) -> Poll<io::Result<()>> {
        self.state.check()?;
        let filled = buf.filled().len();
        let mut step = self.state.process_incoming(buf, op)?;
        loop {
            match step {
                Step::Done => return Poll::Ready(Ok(())),
                Step::Continue => return Poll::Ready(Err(invalid())),
                Step::Transmit => match if matches!(op, Operation::Read) {
                    self.try_drain()
                } else {
                    self.drain(cx)
                } {
                    Poll::Ready(Ok(())) => step = self.state.process_incoming(buf, op)?,
                    Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                    Poll::Pending if matches!(op, Operation::Read) => {
                        if buf.filled().len() > filled {
                            return Poll::Ready(Ok(()));
                        }
                        step = ready!(self.read_more(cx, buf, op))?;
                    }
                    Poll::Pending => return Poll::Pending,
                },
                Step::Read => {
                    if matches!(op, Operation::Read) && buf.filled().len() > filled {
                        return Poll::Ready(Ok(()));
                    }
                    step = ready!(self.read_more(cx, buf, op))?;
                }
            }
        }
    }
}

pub(crate) async fn accept(
    socket: TcpStream,
    config: Arc<rustls::ServerConfig>,
) -> io::Result<TlsStream> {
    let mut stream = TlsStream {
        socket,
        state: Session::new(config)?,
    };
    poll_fn(|cx| stream.drive(cx, &mut ReadBuf::new(&mut []), Operation::Handshake)).await?;
    Ok(stream)
}

impl AsyncRead for TlsStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        this.state.check()?;
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let filled = buf.filled().len();
        this.state.copy_plain(buf);
        if buf.filled().len() > filled {
            return Poll::Ready(Ok(()));
        }
        if let Poll::Ready(Err(error)) = this.try_drain() {
            return this.fail(error);
        }
        if this.state.peer_closed {
            return Poll::Ready(Ok(()));
        }
        match this.drive(cx, buf, Operation::Read) {
            Poll::Ready(Err(error)) => this.fail(error),
            result => result,
        }
    }
}

impl AsyncWrite for TlsStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        this.state.check()?;
        if this.state.close_queued {
            return this.fail(invalid());
        }
        if let Poll::Ready(Err(error)) = this.drain(cx) {
            return this.fail(error);
        }
        if this.state.outgoing.len() - this.state.written >= MAX_PENDING_WRITE {
            return Poll::Pending;
        }
        let n = buf.len().min(16 * 1024);
        if n == 0 {
            return Poll::Ready(Ok(0));
        }
        match this.drive(cx, &mut ReadBuf::new(&mut []), Operation::Write(&buf[..n])) {
            Poll::Ready(Err(error)) => return this.fail(error),
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Ok(())) => {}
        }
        if let Poll::Ready(Err(error)) = this.drain(cx) {
            return this.fail(error);
        }
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        this.state.check()?;
        if let Poll::Ready(Err(error)) = this.drain(cx) {
            return this.fail(error);
        }
        if !this.state.outgoing.is_empty() {
            return Poll::Pending;
        }
        match Pin::new(&mut this.socket).poll_flush(cx) {
            Poll::Ready(Err(error)) => this.fail(error),
            result => result,
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.state.check()?;
        if !self.state.close_queued {
            let result = self.drive(cx, &mut ReadBuf::new(&mut []), Operation::Close);
            match result {
                Poll::Ready(Err(error)) => return self.fail(error),
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Ok(())) => {}
            }
        }
        ready!(self.as_mut().poll_flush(cx))?;
        match Pin::new(&mut self.socket).poll_shutdown(cx) {
            Poll::Ready(Err(error)) => self.fail(error),
            result => result,
        }
    }
}

impl iroh_relay::ExportKeyingMaterial for TlsStream {
    fn export_keying_material<T: AsMut<[u8]>>(
        &self,
        _: T,
        _: &[u8],
        _: Option<&[u8]>,
    ) -> Option<T> {
        // The unbuffered connection has no exporter, so iroh-relay takes its challenge round trip.
        None
    }
}

#[cfg(test)]
#[path = "relay_tls_tests.rs"]
pub(crate) mod tests;
