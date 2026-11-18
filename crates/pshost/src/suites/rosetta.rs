use crate::pipl::{CODE, FOREIGN, Pipl};
use craft_ext_ipc::Fault;

pub const NEEDS_OTHER_HELPER: i32 = -2;

pub fn entry(pipl: &Pipl, label: &str) -> Result<String, Fault> {
    if let Some(entry) = &pipl.entry {
        return Ok(entry.clone());
    }
    let code = String::from_utf8_lossy(&CODE);
    match pipl.foreign {
        Some(_) => Err(Fault {
            code: NEEDS_OTHER_HELPER,
            message: format!(
                "{label} has only {} code; run it in the {} craft-pshost helper",
                String::from_utf8_lossy(&FOREIGN),
                helper_for(FOREIGN)
            ),
        }),
        None => Err(crate::refused(format!("{label} has no {code} entry point for this architecture"))),
    }
}

fn helper_for(code: [u8; 4]) -> &'static str {
    if code == *b"mi64" { "x86_64 (Rosetta)" } else { "arm64" }
}
