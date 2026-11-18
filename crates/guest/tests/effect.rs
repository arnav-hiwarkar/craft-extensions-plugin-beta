#![allow(unsafe_code)]

use craft_guest::{FilterCtx, GpuEffect, Image, JsonValue, LogLevel, MockHost, effect, json};

const GLOW: GpuEffect = GpuEffect::new("@compute @workgroup_size(16, 16, 1) fn glow() {}", "glow").workgroup([16, 16, 1]).params(&["radius", "gain"]);

fn cpu(_: &FilterCtx, _: &mut Image<'_>) -> Result<(), String> {
    Ok(())
}

effect!(cpu = cpu, gpu = GLOW);

#[test]
fn an_effect_hands_its_embedded_shader_to_the_host_and_keeps_its_tile_entry() {
    let host = MockHost::new(|_, _| Ok(JsonValue::Null));
    assert_eq!(craft_abi(), 1);
    assert_eq!(craft_gpu(), 0);
    assert_eq!(
        host.result(),
        Some(
            json!({ "wgsl": "@compute @workgroup_size(16, 16, 1) fn glow() {}", "entry": "glow", "workgroup": [16, 16, 1], "params": ["radius", "gain"] })
        )
    );
    assert_eq!(craft_filter(8, 2, 64, 1, 1), -1);
    assert_eq!(host.logs(), vec![(LogLevel::Error, "the host's context is not in scratch memory".to_owned())]);
}
