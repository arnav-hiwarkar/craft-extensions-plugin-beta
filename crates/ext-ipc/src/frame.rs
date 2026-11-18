use crate::error::Error;
use crate::message::Message;
use craft_ext_core::limits::LIMITS;
use std::io::{self, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};

pub const PROTOCOL: u32 = 1;

const HEADER: usize = 4;
const READ_BUFFER: usize = 64 * 1024;

pub fn encode(message: &Message, out: &mut Vec<u8>) -> Result<(), Error> {
    message.check()?;
    let start = out.len();
    out.extend_from_slice(&[0; HEADER]);
    let mut frame = postcard::to_extend(message, std::mem::take(out)).map_err(|_| Error::Malformed)?;
    let len = frame.len() - start - HEADER;
    let prefix = LIMITS.check_frame(len).map_err(Error::from).and_then(|()| u32::try_from(len).map_err(|_| Error::Malformed));
    let result = prefix.map(|len| frame[start..start + HEADER].copy_from_slice(&len.to_le_bytes()));
    if result.is_err() {
        frame.truncate(start);
    }
    *out = frame;
    result
}

pub fn decode(body: &[u8]) -> Result<Message, Error> {
    LIMITS.check_frame(body.len())?;
    let (message, rest) = postcard::take_from_bytes::<Message>(body).map_err(|e| match e {
        postcard::Error::DeserializeUnexpectedEnd => Error::Truncated,
        _ => Error::Malformed,
    })?;
    if !rest.is_empty() {
        return Err(Error::Malformed);
    }
    message.check()?;
    Ok(message)
}

pub fn read_frame<R: Read>(reader: &mut R, body: &mut Vec<u8>) -> Result<(), Error> {
    let mut header = [0u8; HEADER];
    let mut got = 0;
    while got < HEADER {
        match reader.read(&mut header[got..]) {
            Ok(0) if got == 0 => return Err(Error::Closed),
            Ok(0) => return Err(Error::Truncated),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    let len = usize::try_from(u32::from_le_bytes(header)).map_err(|_| Error::Malformed)?;
    LIMITS.check_frame(len)?;
    body.clear();
    let read = reader.take(len as u64).read_to_end(body)?;
    if read < len { Err(Error::Truncated) } else { Ok(()) }
}

pub struct Channel {
    reader: Reader,
    writer: Writer,
}

pub(crate) struct Reader {
    stream: BufReader<UnixStream>,
    body: Vec<u8>,
}

pub(crate) struct Writer {
    stream: UnixStream,
    out: Vec<u8>,
}

impl Channel {
    pub fn pair() -> Result<(Channel, Channel), Error> {
        let (a, b) = UnixStream::pair()?;
        Ok((Channel::new(a)?, Channel::new(b)?))
    }

    pub fn spawn(command: &mut Command) -> Result<(Channel, Child), Error> {
        let (ours, theirs) = UnixStream::pair()?;
        let spawned = command.stdin(Stdio::from(OwnedFd::from(theirs))).spawn();
        command.stdin(Stdio::null());
        Ok((Channel::new(ours)?, spawned?))
    }

    pub fn inherited() -> Result<Channel, Error> {
        let stream = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
        stream.local_addr()?;
        Channel::new(stream)
    }

    fn new(stream: UnixStream) -> Result<Channel, Error> {
        let writer = Writer { stream: stream.try_clone()?, out: Vec::new() };
        Ok(Channel { reader: Reader { stream: BufReader::with_capacity(READ_BUFFER, stream), body: Vec::new() }, writer })
    }

    pub(crate) fn split(self) -> (Reader, Writer) {
        (self.reader, self.writer)
    }

    pub fn send(&mut self, message: &Message) -> Result<(), Error> {
        self.writer.send(message)
    }

    pub fn recv(&mut self) -> Result<Message, Error> {
        self.reader.recv()
    }

    pub fn hello(&mut self) -> Result<(), Error> {
        self.send(&Message::Hello { protocol: PROTOCOL })?;
        match self.recv()? {
            Message::Hello { protocol } if protocol == PROTOCOL => Ok(()),
            Message::Hello { protocol } => Err(Error::Version { ours: PROTOCOL, theirs: protocol }),
            other => Err(Error::Unexpected(other.kind())),
        }
    }
}

impl Reader {
    pub(crate) fn recv(&mut self) -> Result<Message, Error> {
        read_frame(&mut self.stream, &mut self.body)?;
        decode(&self.body)
    }
}

impl Writer {
    pub(crate) fn send(&mut self, message: &Message) -> Result<(), Error> {
        self.out.clear();
        encode(message, &mut self.out)?;
        self.stream.write_all(&self.out).map_err(|e| match e.kind() {
            io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset => Error::Closed,
            _ => Error::Io(e),
        })
    }

    pub(crate) fn close(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}
