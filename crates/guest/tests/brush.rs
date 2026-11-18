#![allow(unsafe_code)]

use craft_guest::{BrushCtx, Image, JsonValue, LogLevel, MockHost, brush, json};

fn dab(_: &BrushCtx, _: &mut Image<'_>) -> Result<(), String> {
    Ok(())
}

brush!(dab);

#[test]
fn a_brush_exports_its_tile_entry_and_refuses_memory_the_host_did_not_hand_it() {
    let host = MockHost::new(|_, _| Ok(JsonValue::Null));
    assert_eq!(craft_abi(), 1);
    assert_eq!(craft_brush(8, 2, 64, 1, 1), -1);
    assert_eq!(host.logs(), vec![(LogLevel::Error, "the host's context is not in scratch memory".to_owned())]);
    let ctx: BrushCtx = craft_guest::serde_json::from_value(json!({
        "params": { "flow": 0.5 }, "at": [70.0, 20.0], "radius": 4.0, "pressure": 0.75,
        "color": [1.0, 0.0, 0.0, 1.0], "origin": [64.0, 16.0], "seed": 9
    }))
    .unwrap();
    assert_eq!((ctx.local(), ctx.values().f("flow")), ([6.0, 4.0], Ok(0.5)));
}
