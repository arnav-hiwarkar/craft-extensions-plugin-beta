use super::{Lent, wasm_call};
use craft_ext_ipc::Cancel;
use craft_ext_kernels as reference;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const BASE: usize = 64;

fn pattern(width: usize, height: usize, salt: usize) -> Vec<f32> {
    (0..width * height)
        .flat_map(|i| {
            let (x, y) = (i % width, i / width);
            let a = [1.0, 0.5, 0.25, 0.75][(x + y + salt) % 4];
            [((x * 7 + salt) % 13) as f32 / 12.0 * a, y as f32 / height as f32 * a, ((x + y) % 5) as f32 / 4.0 * a, a]
        })
        .collect()
}

struct Case {
    op: &'static str,
    args: Value,
    sizes: Vec<(usize, usize)>,
    splats: Vec<f32>,
}

fn case(op: &'static str, args: Value) -> Case {
    Case { op, args, sizes: vec![(37, 23)], splats: Vec::new() }
}

fn with(op: &'static str, args: Value, sizes: &[(usize, usize)]) -> Case {
    Case { op, args, sizes: sizes.to_vec(), splats: Vec::new() }
}

fn bytes(px: &[f32]) -> Vec<u8> {
    px.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn worker(case: &Case) -> (i64, Value, Vec<f32>) {
    let names = ["image", "src", "mask"];
    let mut memory = vec![0u8; BASE];
    let mut args = case.args.clone();
    for (i, (w, h)) in case.sizes.iter().enumerate() {
        args[names[i]] = json!({ "ptr": memory.len(), "width": w, "height": h });
        memory.extend(bytes(&pattern(*w, *h, i)));
    }
    if case.op == "kernel.splat" {
        args["points"] = json!({ "ptr": memory.len(), "count": case.splats.len() / 8 });
        memory.extend(bytes(&case.splats));
    }
    let (w, h) = case.sizes[0];
    let deadline = Instant::now() + Duration::from_secs(60);
    let (code, reply) = wasm_call(case.op, &serde_json::to_vec(&args).unwrap(), &mut memory, &Lent::default(), deadline, &Cancel::default());
    let image = memory[BASE..BASE + w * h * 16].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    (code, serde_json::from_slice(&reply).unwrap(), image)
}

fn expected(case: &Case) -> (Value, Vec<f32>) {
    let mut images: Vec<_> =
        case.sizes.iter().enumerate().map(|(i, (w, h))| reference::Image { width: *w, height: *h, px: pattern(*w, *h, i) }).collect();
    let out = reference::run(case.op, &case.args, &mut images, &case.splats).unwrap();
    (out, images[0].px.iter().map(|v| if v.is_finite() { *v } else { 0.0 }).collect())
}

#[test]
fn every_kernel_moved_from_ext_kernels_gives_its_reference_output_bit_for_bit() {
    let mut cases = vec![
        case("kernel.blur", json!({ "radius": 3.0 })),
        case("kernel.blur", json!({ "radius": 20.0 })),
        case("kernel.blur", json!({ "radius": 4.0, "kind": "box" })),
        case("kernel.directional_blur", json!({ "angle": 30.0, "length": 9.0 })),
        case("kernel.convolve", json!({ "size": 3, "weights": [0, -1, 0, -1, 5, -1, 0, -1, 0], "divisor": 1.0, "bias": 0.01 })),
        case("kernel.morphology", json!({ "radius": 2.0, "op": "dilate" })),
        case("kernel.morphology", json!({ "radius": 3.0, "op": "erode" })),
        case("kernel.bilateral", json!({ "radius": 3.0, "tolerance": 0.1 })),
        case("kernel.color_matrix", json!({ "matrix": [0.5, 0.2, 0.1, 0, 0.05, 0.1, 0.6, 0.1, 0, 0, 0, 0.3, 0.7, 0, 0, 0, 0, 0, 1, 0] })),
        case("kernel.curves", json!({ "rgb": [0.0, 0.3, 1.0], "b": [1.0, 0.0] })),
        with("kernel.blend", json!({ "mode": "overlay", "opacity": 0.7 }), &[(37, 23), (37, 23)]),
        with("kernel.mix", json!({ "amount": 0.4 }), &[(37, 23), (37, 23)]),
        with("kernel.mix_masked", json!({ "amount": 0.9 }), &[(37, 23), (37, 23), (37, 23)]),
        case("kernel.noise", json!({ "scale": 6.0, "octaves": 3, "seed": 9 })),
        case("kernel.noise", json!({ "scale": 4.0, "mode": "multiply", "z": 1.5 })),
        case("kernel.hsl_range", json!({ "hue": [20.0, 200.0], "softness": 0.2 })),
        with("kernel.resample", json!({}), &[(13, 9), (37, 23)]),
        with("kernel.warp_affine", json!({ "matrix": [0.9, 0.1, 2.0, -0.1, 1.1, 1.0] }), &[(30, 20), (37, 23)]),
        case("kernel.histogram", json!({})),
    ];
    cases.push(Case {
        splats: vec![5.0, 6.0, 4.0, 1.0, 0.5, 0.2, 0.8, 0.3, 20.0, 12.0, 9.0, 0.2, 0.9, 0.4, 1.0, 0.0],
        ..case("kernel.splat", json!({}))
    });
    for case in &cases {
        let (code, reply, image) = worker(case);
        let (out, px) = expected(case);
        assert!(code >= 0, "{} {}: {reply}", case.op, case.args);
        assert_eq!(reply, out, "{} {}", case.op, case.args);
        assert_eq!(image, px, "{} {}", case.op, case.args);
    }
}

#[test]
fn a_kernel_past_its_deadline_leaves_the_image_untouched_and_bad_references_are_refused() {
    let mut memory = vec![0u8; BASE + 8 * 8 * 16];
    memory[BASE..].copy_from_slice(&bytes(&pattern(8, 8, 0)));
    let before = memory.clone();
    let args = json!({ "image": { "ptr": BASE, "width": 8, "height": 8 }, "radius": 2.0 });
    let cancel = Cancel::default();
    let late = Instant::now();
    let (code, reply) = wasm_call("kernel.blur", &serde_json::to_vec(&args).unwrap(), &mut memory, &Lent::default(), late, &cancel);
    assert_eq!((code, serde_json::from_slice::<Value>(&reply).unwrap()), (-6, json!({ "error": -6, "message": "the plugin took too long" })));
    assert_eq!(memory, before);

    let outside = json!({ "image": { "ptr": BASE, "width": 9, "height": 8 }, "radius": 2.0 });
    let deadline = Instant::now() + Duration::from_secs(60);
    let (code, reply) = wasm_call("kernel.blur", &serde_json::to_vec(&outside).unwrap(), &mut memory, &Lent::default(), deadline, &cancel);
    assert_eq!(
        (code, serde_json::from_slice::<Value>(&reply).unwrap()),
        (-1, json!({ "error": -1, "message": "image lies outside the plugin's memory" }))
    );

    let (code, reply) = wasm_call(
        "kernel.blur",
        br#"{"image": {"ptr": 64, "width": 8, "height": 8}, "radius": 900}"#,
        &mut memory,
        &Lent::default(),
        deadline,
        &cancel,
    );
    assert_eq!(
        (code, serde_json::from_slice::<Value>(&reply).unwrap()),
        (-1, json!({ "error": -1, "message": "kernel.blur: radius must be 0..=512" }))
    );

    let (code, reply) = wasm_call("nn.run", br#"{"model": "missing"}"#, &mut memory, &Lent::default(), deadline, &cancel);
    assert_eq!(
        (code, serde_json::from_slice::<Value>(&reply).unwrap()),
        (-3, json!({ "error": -3, "message": "nn.run: no model missing is loaded" }))
    );
    assert_eq!(memory, before);
}
