use craft_ext_ipc::{Channel, Message};
use std::time::{Duration, Instant};

#[test]
fn a_frame_round_trip_over_the_socket_pair_is_under_20_microseconds_p50() {
    let (mut host, mut worker) = Channel::pair().unwrap();
    let echo = std::thread::spawn(move || {
        while let Ok(Message::Call { id, args, .. }) = worker.recv() {
            worker.send(&Message::Reply { id, result: Ok(args) }).unwrap();
        }
    });
    let args = vec![0x58, 64].into_iter().chain([7u8; 64]).collect::<Vec<u8>>();
    let mut samples = Vec::with_capacity(5000);
    for id in 0..5200u64 {
        let started = Instant::now();
        host.send(&Message::Call { id, method: "tile.render".into(), args: args.clone() }).unwrap();
        let Message::Reply { id: got, .. } = host.recv().unwrap() else { panic!("expected a reply") };
        assert_eq!(got, id);
        if id >= 200 {
            samples.push(started.elapsed());
        }
    }
    host.send(&Message::Shutdown).unwrap();
    echo.join().unwrap();
    samples.sort();
    let p50 = samples[samples.len() / 2];
    println!("round trip p50 {p50:?} p99 {:?}", samples[samples.len() * 99 / 100]);
    assert!(p50 < Duration::from_micros(20), "p50 {p50:?}");
}
