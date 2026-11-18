use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Return,
    Trap,
}

pub fn legacy_plugin(calls: &[(&str, Value)], end: End) -> Vec<u8> {
    let mut data = Vec::new();
    let mut body = Vec::new();
    for (op, args) in calls {
        let args = args.to_string();
        for text in [op.as_bytes(), args.as_bytes()] {
            body.push(0x41);
            sleb(&mut body, data.len() as i64);
            body.push(0x41);
            sleb(&mut body, text.len() as i64);
            data.extend_from_slice(text);
        }
        body.extend_from_slice(&[0x10, 0x00, 0x1a]);
    }
    match end {
        End::Return => body.extend_from_slice(&[0x41, 0x00]),
        End::Trap => body.push(0x00),
    }
    body.push(0x0b);
    let mut code = vec![0x00];
    code.extend_from_slice(&body);
    let mut module = b"\0asm\x01\0\0\0".to_vec();
    section(&mut module, 1, &[&[0x02, 0x60, 0x04, 0x7f, 0x7f, 0x7f, 0x7f, 0x01, 0x7f, 0x60, 0x01, 0x7f, 0x01, 0x7f]]);
    section(&mut module, 2, &[&[0x01], &name("craft"), &name("call"), &[0x00, 0x00]]);
    section(&mut module, 3, &[&[0x01, 0x01]]);
    let pages = data.len().div_ceil(65536).max(1) as u64;
    let mut memory = vec![0x01, 0x00];
    uleb(&mut memory, pages);
    section(&mut module, 5, &[&memory]);
    section(&mut module, 7, &[&[0x02], &name("memory"), &[0x02, 0x00], &name("craft_run"), &[0x00, 0x01]]);
    let mut sized = Vec::new();
    uleb(&mut sized, code.len() as u64);
    section(&mut module, 10, &[&[0x01], &sized, &code]);
    let mut segment = vec![0x01, 0x00, 0x41, 0x00, 0x0b];
    uleb(&mut segment, data.len() as u64);
    section(&mut module, 11, &[&segment, &data]);
    module
}

fn name(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    uleb(&mut out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
    out
}

fn section(module: &mut Vec<u8>, id: u8, parts: &[&[u8]]) {
    let content = parts.concat();
    module.push(id);
    uleb(module, content.len() as u64);
    module.extend_from_slice(&content);
}

fn uleb(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn sleb(out: &mut Vec<u8>, mut n: i64) {
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if (n == 0 && byte & 0x40 == 0) || (n == -1 && byte & 0x40 != 0) {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}
