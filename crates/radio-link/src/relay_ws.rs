//! WebSocket framing without a read buffer held by an idle member.
use crate::relay_caps::EndpointSlot;
use bytes::Bytes;
use futures_core::Stream;
use futures_sink::Sink;
use iroh_relay::{
    ExportKeyingMaterial,
    protos::streams::StreamError,
    server::{ClientRateLimit, streams::Bucket},
};
use std::sync::{Arc, Mutex};
use std::{
    cell::RefCell,
    future::Future,
    pin::Pin,
    task::{Context, Poll, ready},
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

// This is iroh-relay 1.3.0's own frame cap.
const MAX_MESSAGE: usize = 1024 * 1024;
const MAX_PENDING_WRITE: usize = 64 * 1024;
thread_local! {
    static SCRATCH: RefCell<Box<[u8; 16 * 1024]>> = RefCell::new(Box::new([0; 16 * 1024]));
}

pub(crate) struct WsStream<IO> {
    io: IO,
    partial: Vec<u8>,
    offset: usize,
    message: Vec<u8>,
    in_message: bool,
    write: Vec<u8>,
    written: usize,
    needs_flush: bool,
    close_sent: bool,
    ended: bool,
    bucket: Option<Bucket>,
    budgets: Vec<Arc<Mutex<Bucket>>>,
    slot: Option<EndpointSlot>,
    refill: Option<Pin<Box<tokio::time::Sleep>>>,
}

enum Frame {
    More,
    Message(Bytes),
    Control,
    Continue,
}

impl<IO> WsStream<IO> {
    pub(crate) fn new(io: IO, rate: Option<ClientRateLimit>) -> Result<Self, StreamError> {
        let bucket = rate
            .map(|cfg| {
                let rate = u32::from(cfg.bytes_per_second);
                Bucket::new(
                    cfg.max_burst_bytes.map_or(rate / 10, u32::from) as i64,
                    rate as i64,
                    Duration::from_millis(100),
                )
                .map_err(|_| StreamError::from_display("the rate limit is not usable"))
            })
            .transpose()?;
        Ok(Self {
            io,
            partial: Vec::new(),
            offset: 0,
            message: Vec::new(),
            in_message: false,
            write: Vec::new(),
            written: 0,
            needs_flush: false,
            close_sent: false,
            ended: false,
            bucket,
            budgets: vec![],
            slot: None,
            refill: None,
        })
    }

    pub(crate) fn attach(&mut self, budgets: Vec<Arc<Mutex<Bucket>>>, slot: EndpointSlot) {
        self.budgets = budgets;
        self.slot = Some(slot);
    }

    #[cfg(test)]
    fn held(&self) -> usize {
        self.partial.capacity() + self.message.capacity() + self.write.capacity()
    }

    fn queue(&mut self, opcode: u8, payload: &[u8]) {
        self.write.push(0x80 | opcode);
        match payload.len() {
            0..=125 => self.write.push(payload.len() as u8),
            126..=65535 => {
                self.write.push(126);
                self.write
                    .extend_from_slice(&(payload.len() as u16).to_be_bytes());
            }
            _ => {
                self.write.push(127);
                self.write
                    .extend_from_slice(&(payload.len() as u64).to_be_bytes());
            }
        }
        self.write.extend_from_slice(payload);
    }

    fn decode(&mut self) -> Result<Frame, (&'static str, u16)> {
        let data = &self.partial[self.offset..];
        if data.len() < 2 {
            return Ok(Frame::More);
        }
        let fin = data[0] & 0x80 != 0;
        let opcode = data[0] & 15;
        if data[0] & 0x70 != 0 {
            return Err(("a reserved bit was set", 1002));
        }
        if data[1] & 0x80 == 0 {
            return Err(("a frame was not masked", 1002));
        }
        match opcode {
            1 => return Err(("a text frame", 1003)),
            0 | 2 | 8 | 9 | 10 => {}
            _ => return Err(("an unknown frame type", 1002)),
        }
        let (len, header) = match data[1] & 127 {
            126 => {
                if data.len() < 4 {
                    return Ok(Frame::More);
                }
                (u16::from_be_bytes([data[2], data[3]]) as u64, 4)
            }
            127 => {
                if data.len() < 10 {
                    return Ok(Frame::More);
                }
                let mut bytes = [0; 8];
                bytes.copy_from_slice(&data[2..10]);
                let len = u64::from_be_bytes(bytes);
                if len >> 63 != 0 {
                    return Err(("a frame length out of range", 1002));
                }
                (len, 10)
            }
            len => (len as u64, 2),
        };
        if opcode >= 8 && (!fin || len > 125) {
            return Err(("a control frame too long or fragmented", 1002));
        }
        if opcode < 8 && len > (MAX_MESSAGE - self.message.len()) as u64 {
            return Err(("a message too long", 1009));
        }
        if opcode == 0 && !self.in_message {
            return Err(("a continuation with no message", 1002));
        }
        if opcode == 2 && self.in_message {
            return Err(("a new message inside a message", 1002));
        }
        let len = len as usize;
        if data.len() < header + 4 + len {
            return Ok(Frame::More);
        }
        let mask = &data[header..header + 4];
        let payload: Vec<u8> = data[header + 4..header + 4 + len]
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ mask[i % 4])
            .collect();
        self.offset += header + 4 + len;
        if self.offset == self.partial.len() {
            self.partial = Vec::new();
            self.offset = 0;
        }
        match opcode {
            2 if fin => Ok(Frame::Message(Bytes::from(payload))),
            2 => {
                self.message = payload;
                self.in_message = true;
                Ok(Frame::Continue)
            }
            0 => {
                self.message.reserve(payload.len());
                self.message.extend_from_slice(&payload);
                if fin {
                    self.in_message = false;
                    Ok(Frame::Message(Bytes::from(std::mem::take(
                        &mut self.message,
                    ))))
                } else {
                    Ok(Frame::Continue)
                }
            }
            9 => {
                // RFC 6455 permits skipping pongs; bound output when the peer is not reading.
                if self.write.len() < MAX_PENDING_WRITE {
                    self.write.reserve_exact(2 + payload.len());
                    self.queue(10, &payload);
                    self.needs_flush = true;
                }
                Ok(Frame::Control)
            }
            8 => {
                if !self.close_sent {
                    self.queue(
                        8,
                        if payload.len() >= 2 {
                            &payload[..2]
                        } else {
                            &[]
                        },
                    );
                    self.close_sent = true;
                    self.needs_flush = true;
                }
                self.ended = true;
                Ok(Frame::Control)
            }
            _ => Ok(Frame::Continue),
        }
    }
}

impl<IO: ExportKeyingMaterial> ExportKeyingMaterial for WsStream<IO> {
    fn export_keying_material<T: AsMut<[u8]>>(
        &self,
        output: T,
        label: &[u8],
        context: Option<&[u8]>,
    ) -> Option<T> {
        self.io.export_keying_material(output, label, context)
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> WsStream<IO> {
    fn flush_controls(&mut self, cx: &mut Context<'_>) -> Result<(), StreamError> {
        if self.needs_flush {
            match Pin::new(&mut *self).poll_flush(cx) {
                Poll::Ready(Ok(())) => self.needs_flush = false,
                Poll::Ready(Err(error)) => {
                    self.ended = true;
                    return Err(error);
                }
                Poll::Pending => {}
            }
        }
        Ok(())
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> Stream for WsStream<IO> {
    type Item = Result<Bytes, StreamError>;
    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.ended {
            return Poll::Ready(this.flush_controls(cx).err().map(Err));
        }
        loop {
            // Shared debt holds even a complete frame until its reserved bytes refill.
            if !this.budgets.is_empty()
                && let Some(refill) = &mut this.refill
            {
                ready!(refill.as_mut().poll(cx));
                this.refill = None;
            }
            match this.decode() {
                Ok(Frame::Message(bytes)) => {
                    return Poll::Ready(Some(this.flush_controls(cx).map(|()| bytes)));
                }
                Ok(Frame::Continue) => continue,
                Ok(Frame::Control) => {
                    if this.ended {
                        return Poll::Ready(this.flush_controls(cx).err().map(Err));
                    }
                    continue;
                }
                Err((message, status)) => {
                    if !this.close_sent {
                        this.queue(8, &status.to_be_bytes());
                        this.close_sent = true;
                    }
                    let flushed = Pin::new(&mut *this).poll_flush(cx);
                    this.ended = true;
                    return Poll::Ready(Some(Err(match flushed {
                        Poll::Ready(Err(error)) => error,
                        _ => StreamError::from_display(message),
                    })));
                }
                Ok(Frame::More) => {}
            }
            if let Err(error) = this.flush_controls(cx) {
                return Poll::Ready(Some(Err(error)));
            }
            if let Some(refill) = &mut this.refill {
                ready!(refill.as_mut().poll(cx));
                this.refill = None;
            }
            if this.offset > 0 {
                this.partial.drain(..this.offset);
                this.partial.shrink_to_fit();
                this.offset = 0;
            }
            let read = SCRATCH.with(|scratch| {
                let mut scratch = scratch.borrow_mut();
                let mut buf = ReadBuf::new(&mut **scratch);
                match Pin::new(&mut this.io).poll_read(cx, &mut buf) {
                    Poll::Pending => Poll::Pending,
                    Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
                    Poll::Ready(Ok(())) => {
                        let n = buf.filled().len();
                        this.partial.reserve(n);
                        this.partial.extend_from_slice(buf.filled());
                        Poll::Ready(Ok(n))
                    }
                }
            });
            let n = match ready!(read) {
                Ok(n) => n,
                Err(error) => {
                    this.ended = true;
                    return Poll::Ready(Some(Err(StreamError::from_std(error))));
                }
            };
            if n == 0 {
                this.ended = true;
                return if this.partial.is_empty() && this.message.is_empty() && !this.in_message {
                    Poll::Ready(None)
                } else {
                    Poll::Ready(Some(Err(StreamError::from_display(
                        "the connection ended inside a frame",
                    ))))
                };
            }
            let mut until = this
                .bucket
                .as_mut()
                .and_then(|bucket| bucket.consume(n).err());
            for budget in &this.budgets {
                let Ok(mut bucket) = budget.lock() else {
                    this.ended = true;
                    return Poll::Ready(Some(Err(StreamError::from_display(
                        "the network budget is not usable",
                    ))));
                };
                if let Err(instant) = bucket.consume(n) {
                    until = Some(until.map_or(instant, |previous| previous.max(instant)));
                }
            }
            if let Some(instant) = until {
                this.refill = Some(Box::pin(tokio::time::sleep_until(instant)));
            }
        }
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> Sink<Bytes> for WsStream<IO> {
    type Error = StreamError;
    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if self.write.len() >= MAX_PENDING_WRITE {
            self.as_mut().poll_flush(cx)
        } else {
            Poll::Ready(Ok(()))
        }
    }
    fn start_send(mut self: Pin<&mut Self>, bytes: Bytes) -> Result<(), Self::Error> {
        if self.close_sent || self.ended {
            return Err(StreamError::from_display("the connection is closed"));
        }
        self.queue(2, &bytes);
        Ok(())
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        let this = self.get_mut();
        while this.written < this.write.len() {
            let n = match Pin::new(&mut this.io).poll_write(cx, &this.write[this.written..]) {
                Poll::Pending => {
                    if this.written > 0 {
                        this.write.drain(..this.written);
                        this.written = 0;
                    }
                    return Poll::Pending;
                }
                Poll::Ready(result) => result.map_err(StreamError::from_std)?,
            };
            if n == 0 {
                return Poll::Ready(Err(StreamError::from_display("the connection is closed")));
            }
            this.written += n;
        }
        this.write = Vec::new();
        this.written = 0;
        Pin::new(&mut this.io)
            .poll_flush(cx)
            .map_err(StreamError::from_std)
    }
    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if !self.close_sent {
            self.queue(8, &1000u16.to_be_bytes());
            self.close_sent = true;
        }
        ready!(self.as_mut().poll_flush(cx))?;
        Pin::new(&mut self.io)
            .poll_shutdown(cx)
            .map_err(StreamError::from_std)
    }
}

#[cfg(test)]
#[path = "relay_ws_tests.rs"]
mod tests;
