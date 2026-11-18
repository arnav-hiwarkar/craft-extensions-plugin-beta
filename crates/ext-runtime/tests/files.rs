use craft_ext_core::id::ExtensionId;
use craft_ext_ipc::Buffer;
use craft_ext_runtime::files::{Dialogs, Files, INLINE_BYTES, LENT_BYTES, Pick};
use craft_ext_runtime::host::Code;
use craft_media::isobmff::{AvcConfig, Brand, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
use serde_json::{Value, json};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

struct Chooses(Option<PathBuf>);

impl Dialogs for Chooses {
    fn pick(&mut self, _: &ExtensionId, _: Pick, _: &str) -> Option<PathBuf> {
        self.0.take()
    }
}

fn plugin() -> ExtensionId {
    ExtensionId::new("org.example.files").unwrap()
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

fn granted(root: &Path) -> (Files, PathBuf) {
    let folder = root.join("granted");
    fs::create_dir_all(&folder).unwrap();
    let mut files = Files::open(&root.join("state/folders.json")).unwrap();
    let picked = files.serve(&plugin(), "fs.pick", &json!({ "mode": "folder" }), &mut Chooses(Some(folder.clone()))).unwrap();
    let real = PathBuf::from(picked["path"].as_str().unwrap());
    (files, real)
}

fn serve(files: &mut Files, op: &str, args: Value) -> Result<Value, craft_ext_runtime::host::OpError> {
    files.serve(&plugin(), op, &args, &mut Chooses(None))
}

#[test]
fn a_granted_folder_is_read_written_listed_and_remembered() {
    let root = tempfile::tempdir().unwrap();
    let (mut files, folder) = granted(root.path());
    let note = folder.join("note.txt");
    assert_eq!(serve(&mut files, "fs.write", json!({ "path": text(&note), "text": "hi" })).unwrap()["bytes"], json!(2));
    assert_eq!(serve(&mut files, "fs.read", json!({ "path": text(&note) })).unwrap(), json!({ "data": [104, 105] }));
    serve(&mut files, "fs.mkdir", json!({ "path": text(&folder.join("sub")) })).unwrap();
    assert_eq!(
        serve(&mut files, "fs.list", json!({ "path": text(&folder) })).unwrap(),
        json!([{ "name": "note.txt", "dir": false, "link": false }, { "name": "sub", "dir": true, "link": false }])
    );
    assert_eq!(serve(&mut files, "fs.stat", json!({ "path": text(&note) })).unwrap()["size"], json!(2));
    let reopened = Files::open(&root.path().join("state/folders.json")).unwrap();
    assert_eq!(reopened.folders(&plugin()), std::slice::from_ref(&folder));
    let mut reopened = reopened;
    assert_eq!(serve(&mut reopened, "fs.read", json!({ "path": text(&note) })).unwrap(), json!({ "data": [104, 105] }));
    let refused = serve(&mut reopened, "fs.remove", json!({ "path": text(&folder) })).unwrap_err();
    assert_eq!(refused.code, Code::Denied);
}

#[test]
fn a_path_outside_a_granted_folder_is_refused_even_through_a_symlink() {
    let root = tempfile::tempdir().unwrap();
    let (mut files, folder) = granted(root.path());
    let secret = root.path().join("secret.txt");
    fs::write(&secret, "private").unwrap();
    std::os::unix::fs::symlink(&secret, folder.join("link.txt")).unwrap();
    std::os::unix::fs::symlink(root.path(), folder.join("up")).unwrap();
    std::os::unix::fs::symlink(root.path().join("missing.txt"), folder.join("dangling.txt")).unwrap();
    for (op, args) in [
        ("fs.read", json!({ "path": text(&secret) })),
        ("fs.read", json!({ "path": text(&folder.join("link.txt")) })),
        ("fs.read", json!({ "path": text(&folder.join("up/secret.txt")) })),
        ("fs.write", json!({ "path": text(&folder.join("link.txt")), "text": "x" })),
        ("fs.write", json!({ "path": text(&folder.join("up/new.txt")), "text": "x" })),
        ("fs.write", json!({ "path": text(&folder.join("dangling.txt")), "text": "x" })),
        ("fs.list", json!({ "path": text(&folder.join("up")) })),
    ] {
        let error = serve(&mut files, op, args.clone()).unwrap_err();
        assert_eq!(error.code, Code::Denied, "{op} {args}");
    }
    assert_eq!(serve(&mut files, "fs.read", json!({ "path": format!("{}/../secret.txt", text(&folder)) })).unwrap_err().code, Code::Invalid);
    assert_eq!(fs::read_to_string(&secret).unwrap(), "private");
    assert!(!root.path().join("new.txt").exists() && !root.path().join("missing.txt").exists());
}

#[test]
fn a_picked_file_opens_for_reading_only() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("photo.raw");
    fs::write(&file, [1, 2, 3]).unwrap();
    let mut files = Files::open(&root.path().join("folders.json")).unwrap();
    let picked = files.serve(&plugin(), "fs.pick", &json!({ "mode": "open" }), &mut Chooses(Some(file.clone()))).unwrap();
    let path = picked["path"].as_str().unwrap().to_owned();
    assert_eq!(serve(&mut files, "fs.read", json!({ "path": path, "offset": 1 })).unwrap(), json!({ "data": [2, 3] }));
    assert_eq!(serve(&mut files, "fs.write", json!({ "path": path, "data": [9] })).unwrap_err().code, Code::Denied);
    assert_eq!(files.serve(&plugin(), "fs.pick", &json!({}), &mut Chooses(None)).unwrap(), json!({ "path": null }));
    assert!(files.folders(&plugin()).is_empty());
}

#[test]
fn a_large_read_is_lent_as_shared_memory() {
    let root = tempfile::tempdir().unwrap();
    let (mut files, folder) = granted(root.path());
    let big: Vec<u8> = (0..INLINE_BYTES * 3 + 5).map(|n| (n % 251) as u8).collect();
    let path = folder.join("big.bin");
    fs::write(&path, &big).unwrap();
    let read = serve(&mut files, "fs.read", json!({ "path": text(&path) })).unwrap();
    assert_eq!(read, json!({ "lease": 1, "bytes": big.len() }));
    let lent = Buffer::open(&files.lease(&plugin(), 1).unwrap()).unwrap();
    assert_eq!(&lent.pixels()[..big.len()], big.as_slice());
    files.release(&plugin(), 1);
    assert!(files.lease(&plugin(), 1).is_none());
}

#[test]
fn lent_reads_belong_to_one_plugin_and_are_capped_until_released() {
    let root = tempfile::tempdir().unwrap();
    let (mut files, folder) = granted(root.path());
    let big = folder.join("big.bin");
    fs::write(&big, vec![7u8; INLINE_BYTES * 2]).unwrap();
    let huge = folder.join("huge.bin");
    fs::File::create(&huge).unwrap().set_len(LENT_BYTES as u64).unwrap();
    assert_eq!(serve(&mut files, "fs.read", json!({ "path": text(&big) })).unwrap(), json!({ "lease": 1, "bytes": INLINE_BYTES * 2 }));
    let refused = serve(&mut files, "fs.read", json!({ "path": text(&huge) })).unwrap_err();
    assert_eq!(refused.code, Code::Budget);
    assert_eq!(
        refused.message,
        format!("this plugin already holds 131072 lent bytes; release earlier reads before lending {LENT_BYTES} more (at most {LENT_BYTES})")
    );
    let other = ExtensionId::new("org.example.other").unwrap();
    assert!(files.lease(&other, 1).is_none());
    files.release(&other, 1);
    assert!(files.lease(&plugin(), 1).is_some());
    files.stopped(&plugin());
    assert!(files.lease(&plugin(), 1).is_none());
    assert_eq!(serve(&mut files, "fs.read", json!({ "path": text(&big) })).unwrap(), json!({ "lease": 2, "bytes": INLINE_BYTES * 2 }));
    files.forget(&plugin()).unwrap();
    assert!(files.lease(&plugin(), 2).is_none());
    assert_eq!(serve(&mut files, "fs.read", json!({ "path": text(&big) })).unwrap_err().code, Code::Denied);
}

#[test]
fn media_decode_reads_tracks_and_samples_from_a_granted_file() {
    let root = tempfile::tempdir().unwrap();
    let (mut files, folder) = granted(root.path());
    let mut writer = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
    let video = writer
        .add_track(TrackConfig::new(SampleEntry::avc(AvcConfig::new(vec![vec![0x67, 0x64, 0, 0x1F]], vec![vec![0x68]], 4), 64, 48), 25))
        .unwrap();
    for n in 0..3u8 {
        writer.write_sample(video, WriteSample { data: &[n; 6], duration: 1, composition_offset: 0, is_sync: n == 0 }).unwrap();
    }
    let path = folder.join("clip.mp4");
    fs::write(&path, writer.finish().unwrap().into_inner()).unwrap();
    let info = serve(&mut files, "media.decode", json!({ "path": text(&path) })).unwrap();
    assert_eq!(
        info["tracks"],
        json!([{ "id": 1, "kind": "video", "codec": "H.264", "width": 64, "height": 48, "timescale": 25, "duration": 3, "samples": 3 }])
    );
    let sample = serve(&mut files, "media.decode", json!({ "path": text(&path), "track": 0, "sample": 2 })).unwrap();
    assert_eq!(sample, json!({ "track": 0, "sample": 2, "pts": 2, "dts": 2, "duration": 1, "sync": false, "data": [2, 2, 2, 2, 2, 2] }));
    let outside = root.path().join("clip.mp4");
    fs::copy(&path, &outside).unwrap();
    assert_eq!(serve(&mut files, "media.decode", json!({ "path": text(&outside) })).unwrap_err().code, Code::Denied);
}
