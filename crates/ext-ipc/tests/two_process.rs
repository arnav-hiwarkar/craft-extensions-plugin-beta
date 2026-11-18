use craft_ext_ipc::{Access, Buffer, Channel, Error, Format, Layout, Message};
use std::process::Command;

const CHILD: &str = "CRAFT_EXT_IPC_TWO_PROCESS_CHILD";
const CRASH: &str = "CRAFT_EXT_IPC_TWO_PROCESS_CRASH";

fn pattern(x: u32, y: u32) -> [u8; 4] {
    [x as u8, y as u8, (x * y) as u8, 255]
}

fn child() {
    let mut channel = Channel::inherited().unwrap();
    channel.hello().unwrap();
    let Message::Lease(lease) = channel.recv().unwrap() else { panic!("expected a lease") };
    let mut buffer = Buffer::open(&lease).unwrap();
    let layout = buffer.layout();
    for y in 0..layout.height {
        let row = buffer.row_mut(y).unwrap();
        for x in 0..layout.width {
            row[x as usize * 4..][..4].copy_from_slice(&pattern(x, y));
        }
    }
    channel.send(&Message::Release { id: lease.id }).unwrap();
    assert_eq!(channel.recv().unwrap(), Message::Shutdown);
}

#[test]
fn a_child_writes_a_leased_buffer_the_parent_reads() {
    if std::env::var_os(CHILD).is_some() {
        return child();
    }
    let layout = Layout::strided(Format::Rgba8, 37, 23, 160).unwrap();
    let buffer = Buffer::create(layout).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "a_child_writes_a_leased_buffer_the_parent_reads", "--nocapture"]).env(CHILD, "1");
    let (mut channel, mut process) = Channel::spawn(&mut command).unwrap();
    channel.hello().unwrap();
    channel.send(&Message::Lease(buffer.lease(11, Access::ReadWrite))).unwrap();
    assert_eq!(channel.recv().unwrap(), Message::Release { id: 11 });
    for y in 0..23 {
        let row = buffer.row(y).unwrap();
        for x in 0..37 {
            assert_eq!(row[x as usize * 4..][..4], pattern(x, y));
        }
    }
    assert_eq!(buffer.pixels()[148..160], [0; 12]);
    channel.send(&Message::Shutdown).unwrap();
    assert!(process.wait().unwrap().success());
}

#[test]
fn a_child_that_dies_without_shutdown_closes_the_channel_while_the_command_lives() {
    if std::env::var_os(CRASH).is_some() {
        Channel::inherited().unwrap().hello().unwrap();
        std::process::exit(3);
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "a_child_that_dies_without_shutdown_closes_the_channel_while_the_command_lives", "--nocapture"]).env(CRASH, "1");
    let (mut channel, mut process) = Channel::spawn(&mut command).unwrap();
    channel.hello().unwrap();
    assert!(matches!(channel.recv(), Err(Error::Closed)));
    assert_eq!(process.wait().unwrap().code(), Some(3));
    drop(command);
}
