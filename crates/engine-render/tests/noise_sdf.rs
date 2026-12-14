//! Noise and signed distance snippets (REN-18, decision 0750), run as a compute shader on the
//! software or hardware GPU and compared with numbers worked out here on the CPU. Skips
//! without an adapter unless SPROUTYARD_REQUIRE_GPU=1.

use engine_render::Gpu;
use std::path::Path;

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

fn lib(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/shaders/lib/{name}.wgsl"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Runs `expr` (WGSL, a `vec4<f32>` made from `p: vec4<f32>`) once for each input, with both
/// snippets in scope, and returns the results.
fn run(gpu: &Gpu, expr: &str, inputs: &[[f32; 4]]) -> Vec<[f32; 4]> {
    let source = format!(
        "{}\n{}\n@group(0) @binding(0) var<storage, read> inp: array<vec4<f32>>;\n\
         @group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>>;\n\
         @compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {{\n\
         let n = arrayLength(&inp);\nif (id.x >= n) {{ return; }}\nlet p = inp[id.x];\n\
         out[id.x] = {expr};\n}}\n",
        lib("noise"),
        lib("sdf")
    );
    let device = &gpu.device;
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("noise_sdf test"),
        source: wgpu::ShaderSource::Wgsl(source.clone().into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("noise_sdf test"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    if let Some(e) = pollster::block_on(scope.pop()) {
        panic!("shader does not compile: {e}\n{source}");
    }
    let bytes = inputs.len() * 16;
    let input = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&input, 0, bytemuck::cast_slice(inputs));
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(inputs.len().div_ceil(64) as u32, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, bytes as u64);
    gpu.queue.submit([encoder.finish()]);
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let data: Vec<[f32; 4]> = bytemuck::cast_slice(&slice.get_mapped_range().expect("range")).to_vec();
    data
}

fn pcg(v: u32) -> u32 {
    let state = v.wrapping_mul(747796405).wrapping_add(2891336453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277803737);
    (word >> 22) ^ word
}

fn cell2(x: i32, y: i32) -> u32 {
    pcg((x as u32).wrapping_add(pcg(y as u32)))
}

fn cell3(x: i32, y: i32, z: i32) -> u32 {
    pcg((x as u32).wrapping_add(pcg((y as u32).wrapping_add(pcg(z as u32)))))
}

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

fn grid(n: usize, scale: f32, z: f32) -> Vec<[f32; 4]> {
    let mut v = Vec::new();
    for j in 0..n {
        for i in 0..n {
            // Offsets keep the points off the lattice.
            v.push([i as f32 * scale + 0.137, j as f32 * scale + 0.291, z, 0.0]);
        }
    }
    v
}

#[test]
fn hashes_match_the_cpu_exactly() {
    let Some(gpu) = gpu() else { return };
    let cells: Vec<[f32; 4]> = (-6..6)
        .flat_map(|x| (-6..6).map(move |y| [x as f32, y as f32, (x * y) as f32 - 3.0, 0.0]))
        .collect();
    let got = run(
        &gpu,
        "vec4<f32>(noise_hash2(vec2<i32>(p.xy)), noise_hash3(vec3<i32>(p.xyz)), f32(noise_pcg(bitcast<u32>(i32(p.x))) & 0xffffffu), 0.0)",
        &cells,
    );
    for (c, g) in cells.iter().zip(&got) {
        let (x, y, z) = (c[0] as i32, c[1] as i32, c[2] as i32);
        assert_eq!(g[0], unit(cell2(x, y)), "hash2 at {x},{y}");
        assert_eq!(g[1], unit(cell3(x, y, z)), "hash3 at {x},{y},{z}");
        assert_eq!(g[2], (pcg(x as u32) & 0xff_ffff) as f32, "pcg at {x}");
        assert!((0.0..1.0).contains(&g[0]) && (0.0..1.0).contains(&g[1]));
    }
    // The spread is even: the mean of 144 numbers is near a half.
    let mean = got.iter().map(|g| g[0]).sum::<f32>() / got.len() as f32;
    assert!((mean - 0.5).abs() < 0.08, "mean {mean}");
}

#[test]
fn value_noise_is_the_cell_hash_at_whole_numbers_and_smooth_between() {
    let Some(gpu) = gpu() else { return };
    let cells: Vec<[f32; 4]> = (-3..3)
        .map(|x| [x as f32, (x * 2 + 1) as f32, (x - 1) as f32, 0.0])
        .collect();
    let got = run(
        &gpu,
        "vec4<f32>(noise_value2(p.xy), noise_value3(p.xyz), 0.0, 0.0)",
        &cells,
    );
    for (c, g) in cells.iter().zip(&got) {
        let (x, y, z) = (c[0] as i32, c[1] as i32, c[2] as i32);
        assert_eq!(g[0], unit(cell2(x, y)));
        assert_eq!(g[1], unit(cell3(x, y, z)));
    }
    let a = grid(32, 0.37, 0.4);
    let near: Vec<[f32; 4]> = a.iter().map(|p| [p[0] + 0.002, p[1], p[2], 0.0]).collect();
    let ga = run(
        &gpu,
        "vec4<f32>(noise_value2(p.xy), noise_value3(p.xyz), 0.0, 0.0)",
        &a,
    );
    let gb = run(
        &gpu,
        "vec4<f32>(noise_value2(p.xy), noise_value3(p.xyz), 0.0, 0.0)",
        &near,
    );
    for (u, v) in ga.iter().zip(&gb) {
        assert!((0.0..1.0).contains(&u[0]) && (0.0..1.0).contains(&u[1]));
        assert!(
            (u[0] - v[0]).abs() < 0.02 && (u[1] - v[1]).abs() < 0.02,
            "no jumps"
        );
    }
}

#[test]
fn gradient_noise_is_zero_on_the_lattice_and_stays_within_one() {
    let Some(gpu) = gpu() else { return };
    let lattice: Vec<[f32; 4]> = (-4..4)
        .map(|x| [x as f32, (3 - x) as f32, (x + 2) as f32, 0.0])
        .collect();
    for g in run(
        &gpu,
        "vec4<f32>(noise_gradient2(p.xy), noise_gradient3(p.xyz), 0.0, 0.0)",
        &lattice,
    ) {
        assert!(g[0].abs() < 1e-6 && g[1].abs() < 1e-6, "{g:?}");
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    let pts = grid(96, 0.171, 0.613);
    for g in run(
        &gpu,
        "vec4<f32>(noise_gradient2(p.xy), noise_gradient3(p.xyz), 0.0, 0.0)",
        &pts,
    ) {
        for k in 0..2 {
            lo[k] = lo[k].min(g[k]);
            hi[k] = hi[k].max(g[k]);
        }
    }
    for k in 0..2 {
        assert!(lo[k] >= -1.0001 && hi[k] <= 1.0001, "{k}: {} {}", lo[k], hi[k]);
        assert!(
            lo[k] < -0.5 && hi[k] > 0.5,
            "{k} uses its range: {} {}",
            lo[k],
            hi[k]
        );
    }
}

#[test]
fn cellular_noise_matches_a_cpu_search_of_the_same_points() {
    let Some(gpu) = gpu() else { return };
    let pts = grid(24, 0.29, 0.0);
    let got = run(&gpu, "vec4<f32>(noise_cellular2(p.xy), 0.0, 0.0)", &pts);
    for (p, g) in pts.iter().zip(&got) {
        let (cx, cy) = (p[0].floor() as i32, p[1].floor() as i32);
        let mut d: Vec<f32> = Vec::new();
        for oy in -1..=1 {
            for ox in -1..=1 {
                let h = cell2(cx + ox, cy + oy);
                let fx = (cx + ox) as f32 + unit(h);
                let fy = (cy + oy) as f32 + unit(pcg(h));
                d.push(((p[0] - fx).powi(2) + (p[1] - fy).powi(2)).sqrt());
            }
        }
        d.sort_by(f32::total_cmp);
        assert!(
            (g[0] - d[0]).abs() < 1e-4 && (g[1] - d[1]).abs() < 1e-4,
            "{p:?}: {g:?} vs {} {}",
            d[0],
            d[1]
        );
        assert!(g[0] <= g[1] && g[0] < 1.5);
    }
    let got3 = run(
        &gpu,
        "vec4<f32>(noise_cellular3(p.xyz), 0.0, 0.0)",
        &grid(16, 0.43, 0.77),
    );
    for g in got3 {
        assert!(g[0] >= 0.0 && g[0] <= g[1] && g[0] < 1.8, "{g:?}");
    }
}

#[test]
fn fractal_sums_stay_in_range_and_octaves_are_held_to_one_through_eight() {
    let Some(gpu) = gpu() else { return };
    let pts = grid(40, 0.23, 0.31);
    let got = run(
        &gpu,
        "vec4<f32>(noise_fbm2(p.xy, 5), noise_fbm3(p.xyz, 4), noise_gfbm2(p.xy, 5), noise_gfbm3(p.xyz, 4))",
        &pts,
    );
    for g in got {
        assert!((0.0..1.0).contains(&g[0]) && (0.0..1.0).contains(&g[1]), "{g:?}");
        assert!(g[2].abs() <= 1.0001 && g[3].abs() <= 1.0001, "{g:?}");
    }
    let one = [[0.7, 1.3, 0.2, 0.0]];
    let a = run(
        &gpu,
        "vec4<f32>(noise_fbm2(p.xy, 0), noise_fbm2(p.xy, -5), noise_fbm2(p.xy, 1), noise_fbm2(p.xy, 8))",
        &one,
    );
    let b = run(
        &gpu,
        "vec4<f32>(noise_fbm2(p.xy, 1), noise_fbm2(p.xy, 1), noise_fbm2(p.xy, 1), noise_fbm2(p.xy, 100))",
        &one,
    );
    assert_eq!(
        (a[0][0], a[0][1], a[0][2], a[0][3]),
        (b[0][0], b[0][1], b[0][2], b[0][3])
    );
    // Warping moves a point by less than `amount` per axis and is deterministic.
    let w = run(&gpu, "vec4<f32>(noise_warp2(p.xy, 0.5) - p.xy, 0.0, 0.0)", &pts);
    assert!(w.iter().all(|v| v[0].abs() <= 0.5 && v[1].abs() <= 0.5));
}

#[test]
fn distance_shapes_give_the_known_numbers() {
    let Some(gpu) = gpu() else { return };
    // Each row: (expression, expected).
    let cases: &[(&str, f32)] = &[
        ("sdf_circle(vec2<f32>(3.0, 4.0), 2.0)", 3.0),
        ("sdf_circle(vec2<f32>(0.5, 0.0), 2.0)", -1.5),
        ("sdf_box(vec2<f32>(3.0, 0.0), vec2<f32>(1.0, 1.0))", 2.0),
        ("sdf_box(vec2<f32>(0.5, 0.0), vec2<f32>(1.0, 1.0))", -0.5),
        (
            "sdf_box(vec2<f32>(2.0, 2.0), vec2<f32>(1.0, 1.0))",
            std::f32::consts::SQRT_2,
        ),
        (
            "sdf_round_box(vec2<f32>(2.0, 0.0), vec2<f32>(1.0, 1.0), 0.25)",
            1.0,
        ),
        (
            "sdf_round_box(vec2<f32>(2.0, 2.0), vec2<f32>(1.0, 1.0), 1.0)",
            2.0 * std::f32::consts::SQRT_2 - 1.0,
        ),
        (
            "sdf_segment(vec2<f32>(1.0, 2.0), vec2<f32>(0.0, 0.0), vec2<f32>(4.0, 0.0), 0.5)",
            1.5,
        ),
        (
            "sdf_segment(vec2<f32>(-3.0, 4.0), vec2<f32>(0.0, 0.0), vec2<f32>(4.0, 0.0), 0.0)",
            5.0,
        ),
        (
            "sdf_segment(vec2<f32>(1.0, 1.0), vec2<f32>(2.0, 2.0), vec2<f32>(2.0, 2.0), 0.0)",
            std::f32::consts::SQRT_2,
        ),
        ("sdf_ring(vec2<f32>(5.0, 0.0), 3.0, 0.5)", 1.5),
        ("sdf_ring(vec2<f32>(3.2, 0.0), 3.0, 0.5)", -0.3),
        (
            "sdf_triangle(vec2<f32>(-1.0, 0.0), vec2<f32>(0.0, 0.0), vec2<f32>(2.0, 0.0), vec2<f32>(0.0, 2.0))",
            1.0,
        ),
        (
            "sdf_triangle(vec2<f32>(0.5, 0.5), vec2<f32>(0.0, 0.0), vec2<f32>(2.0, 0.0), vec2<f32>(0.0, 2.0))",
            -0.5,
        ),
        (
            "sdf_triangle(vec2<f32>(0.5, 0.5), vec2<f32>(0.0, 0.0), vec2<f32>(0.0, 2.0), vec2<f32>(2.0, 0.0))",
            -0.5,
        ),
        ("sdf_sphere3(vec3<f32>(0.0, 3.0, 4.0), 2.0)", 3.0),
        (
            "sdf_box3(vec3<f32>(3.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0))",
            2.0,
        ),
        (
            "sdf_box3(vec3<f32>(0.0, 0.5, 0.0), vec3<f32>(1.0, 1.0, 1.0))",
            -0.5,
        ),
        (
            "sdf_round_box3(vec3<f32>(2.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0), 0.5)",
            1.0,
        ),
        (
            "sdf_capsule3(vec3<f32>(1.0, 3.0, 0.0), vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(0.0, 2.0, 0.0), 0.5)",
            std::f32::consts::SQRT_2 - 0.5,
        ),
        ("sdf_torus3(vec3<f32>(4.0, 0.0, 0.0), vec2<f32>(3.0, 0.5))", 0.5),
        (
            "sdf_torus3(vec3<f32>(3.0, 0.25, 0.0), vec2<f32>(3.0, 0.5))",
            -0.25,
        ),
        ("sdf_union(2.0, -1.0)", -1.0),
        ("sdf_subtract(2.0, -1.0)", 2.0),
        ("sdf_subtract(-2.0, -1.0)", 1.0),
        ("sdf_intersect(2.0, -1.0)", 2.0),
        ("sdf_smooth_union(0.0, 0.0, 1.0)", -0.25),
        ("sdf_smooth_union(1.0, 3.0, 1.0)", 1.0),
        ("sdf_smooth_union(1.0, 2.0, 0.0)", 1.0),
        ("sdf_smooth_subtract(2.0, -1.0, 0.5)", 2.0),
        ("sdf_smooth_intersect(-2.0, -1.0, 0.5)", -1.0),
        ("sdf_cover(0.0, 1.0)", 0.5),
        ("sdf_cover(-1.0, 1.0)", 1.0),
        ("sdf_cover(1.0, 1.0)", 0.0),
        ("sdf_outline(0.4, 0.4, 0.2)", 0.5),
        ("sdf_outline(0.0, 0.4, 0.2)", 1.0),
    ];
    for (expr, want) in cases {
        let got = run(&gpu, &format!("vec4<f32>({expr}, 0.0, 0.0, 0.0)"), &[[0.0; 4]]);
        assert!(
            (got[0][0] - want).abs() < 1e-4,
            "{expr}: got {} want {want}",
            got[0][0]
        );
    }
}
