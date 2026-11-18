use craft_ext_core::limits::LimitError;
use craft_ext_ipc::{Access, Buffer, Channel, EngineKind, Error, Fault, Format, Layout, Level, Message, PROTOCOL, decode, encode, read_frame};
use std::io::Cursor;

const MAX_FRAME: usize = 16 * 1024 * 1024;

fn nested(depth: usize) -> Vec<u8> {
    let mut cbor = vec![0x81; depth];
    cbor.push(0x00);
    cbor
}

fn every_message() -> Vec<Message> {
    let buffer = Buffer::create(Layout::packed(Format::Rgba8, 2, 2).unwrap()).unwrap();
    vec![
        Message::Hello { protocol: PROTOCOL },
        Message::Load { engine: EngineKind::Js, manifest: b"id = \"a.b\"".to_vec(), package: vec![9, 9] },
        Message::Event { name: "doc.changed".into(), payload: vec![0x82, 0x01, 0x02] },
        Message::Call { id: 7, method: "render".into(), args: vec![0xf6] },
        Message::Reply { id: 7, result: Ok(vec![0x63, b'a', b'b', b'c']) },
        Message::Reply { id: 8, result: Err(Fault { code: -3, message: "unknown".into() }) },
        Message::Progress { id: 7, done: 3, total: 10 },
        Message::Log { level: Level::Warn, text: "slow".into() },
        Message::Heartbeat { seq: 42 },
        Message::Cancel { id: 7 },
        Message::Shutdown,
        Message::Lease(buffer.lease(5, Access::ReadWrite)),
        Message::Release { id: 5 },
    ]
}

#[test]
fn every_message_round_trips_over_a_socket_pair() {
    let (mut a, mut b) = Channel::pair().unwrap();
    for message in every_message() {
        a.send(&message).unwrap();
        assert_eq!(b.recv().unwrap(), message);
    }
}

#[test]
fn a_frame_is_a_little_endian_length_then_postcard() {
    let mut out = Vec::new();
    encode(&Message::Heartbeat { seq: 3 }, &mut out).unwrap();
    assert_eq!(out, [2, 0, 0, 0, 7, 3]);
    assert_eq!(decode(&out[4..]).unwrap(), Message::Heartbeat { seq: 3 });
}

#[test]
fn hello_agrees_on_the_protocol_and_refuses_another() {
    let (mut a, mut b) = Channel::pair().unwrap();
    let peer = std::thread::spawn(move || b.hello().map(|()| b));
    a.hello().unwrap();
    let mut b = peer.join().unwrap().unwrap();
    b.send(&Message::Hello { protocol: PROTOCOL + 1 }).unwrap();
    assert!(matches!(a.hello(), Err(Error::Version { ours: 1, theirs: 2 })));
}

#[test]
fn a_closed_peer_reads_as_closed() {
    let (mut a, b) = Channel::pair().unwrap();
    drop(b);
    assert!(matches!(a.recv(), Err(Error::Closed)));
}

#[test]
fn an_oversized_length_is_refused_after_reading_only_the_header() {
    let mut input = Cursor::new([0xff, 0xff, 0xff, 0xff, 1, 2, 3]);
    let mut body = Vec::new();
    let refused = read_frame(&mut input, &mut body);
    assert!(matches!(refused, Err(Error::Limit(LimitError::TooLarge { max: MAX_FRAME }))));
    assert_eq!((input.position(), body.capacity()), (4, 0));
}

#[test]
fn a_truncated_frame_is_refused_holding_only_what_arrived() {
    let mut input = Cursor::new([100, 0, 0, 0, 1, 2, 3]);
    let mut body = Vec::new();
    assert!(matches!(read_frame(&mut input, &mut body), Err(Error::Truncated)));
    assert_eq!(body, [1, 2, 3]);
    assert!(matches!(read_frame(&mut Cursor::new([1, 0]), &mut body), Err(Error::Truncated)));
}

#[test]
fn an_over_deep_payload_is_refused_on_both_sides() {
    let deep = Message::Call { id: 1, method: "m".into(), args: nested(65) };
    let mut out = Vec::new();
    assert!(matches!(encode(&deep, &mut out), Err(Error::Limit(LimitError::TooDeep { max: 64 }))));
    assert!(out.is_empty());
    let mut body = vec![3, 1, 1, b'm', 66];
    body.extend(nested(65));
    assert!(matches!(decode(&body), Err(Error::Limit(LimitError::TooDeep { max: 64 }))));
    body[4] = 65;
    body.truncate(5 + 65);
    body[5..].copy_from_slice(&nested(64));
    assert_eq!(decode(&body).unwrap(), Message::Call { id: 1, method: "m".into(), args: nested(64) });
}

#[test]
fn an_inner_length_beyond_the_frame_is_refused_without_allocating_it() {
    let body = [3, 1, 1, b'm', 0xff, 0xff, 0xff, 0xff, 0xff, 0x0f, 0x00];
    assert!(matches!(decode(&body), Err(Error::Truncated)));
    assert!(matches!(decode(&[12, 0]), Err(Error::Malformed)));
    let mut trailing = Vec::new();
    encode(&Message::Shutdown, &mut trailing).unwrap();
    trailing.push(0);
    assert!(matches!(decode(&trailing[4..]), Err(Error::Malformed)));
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn random_message(rng: &mut Rng) -> (Message, usize) {
    let depth = rng.below(80);
    let name: String = (0..rng.below(40)).map(|_| char::from(b'a' + rng.below(26) as u8)).collect();
    let message = match rng.below(4) {
        0 => Message::Call { id: rng.next(), method: name, args: nested(depth) },
        1 => Message::Event { name, payload: nested(depth) },
        2 => Message::Reply { id: rng.next(), result: Ok(nested(depth)) },
        _ => {
            let len = rng.below(4096);
            Message::Load { engine: EngineKind::Wasm, manifest: rng.bytes(len), package: nested(depth) }
        }
    };
    (message, depth)
}

#[test]
fn random_frames_round_trip_or_are_refused_for_depth() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..2000 {
        let (message, depth) = random_message(&mut rng);
        let mut out = Vec::new();
        let depth_matters = !matches!(message, Message::Load { .. });
        match encode(&message, &mut out) {
            Ok(()) => {
                assert!(depth <= 64 || !depth_matters);
                let mut body = Vec::new();
                read_frame(&mut Cursor::new(&out), &mut body).unwrap();
                assert_eq!(decode(&body).unwrap(), message);
            }
            Err(e) => {
                assert!(depth > 64 && depth_matters);
                assert!(matches!(e, Error::Limit(LimitError::TooDeep { max: 64 })));
            }
        }
    }
}

#[test]
fn random_truncations_are_refused() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for _ in 0..2000 {
        let (mut message, _) = random_message(&mut rng);
        if let Message::Call { args, .. } | Message::Event { payload: args, .. } = &mut message {
            *args = nested(3);
        }
        let mut out = Vec::new();
        if encode(&message, &mut out).is_err() {
            continue;
        }
        let cut = rng.below(out.len());
        let mut body = Vec::new();
        let result = read_frame(&mut Cursor::new(&out[..cut]), &mut body);
        if cut == 0 {
            assert!(matches!(result, Err(Error::Closed)));
        } else {
            assert!(matches!(result, Err(Error::Truncated)));
            assert!(body.len() < out.len());
        }
        assert!(decode(&out[4..cut.max(4)]).is_err() || cut == out.len());
    }
}

#[test]
fn random_oversized_lengths_are_refused_before_any_body_is_read() {
    let mut rng = Rng(0xdead_beef_cafe_f00d);
    for _ in 0..2000 {
        let len = MAX_FRAME as u32 + 1 + (rng.next() as u32 % (u32::MAX - MAX_FRAME as u32));
        let mut input = len.to_le_bytes().to_vec();
        input.extend(rng.bytes(16));
        let mut input = Cursor::new(input);
        let mut body = Vec::new();
        assert!(matches!(read_frame(&mut input, &mut body), Err(Error::Limit(LimitError::TooLarge { max: MAX_FRAME }))));
        assert_eq!((input.position(), body.capacity()), (4, 0));
    }
}

#[test]
fn random_corruption_never_panics() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    let frames: Vec<Vec<u8>> = every_message()
        .iter()
        .map(|m| {
            let mut out = Vec::new();
            encode(m, &mut out).unwrap();
            out.split_off(4)
        })
        .collect();
    let mut refused = 0;
    for _ in 0..20_000 {
        let mut body = frames[rng.below(frames.len())].clone();
        for _ in 0..=rng.below(3) {
            let at = rng.below(body.len());
            body[at] = rng.next() as u8;
        }
        refused += usize::from(decode(&body).is_err());
        let len = rng.below(64);
        let _ = decode(&rng.bytes(len));
    }
    assert!(refused > 1000);
}
