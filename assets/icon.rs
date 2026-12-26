//! Regenerate with rustc -O assets/icon.rs -o target/icon.exe; .\target\icon.exe
use std::fs;

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let f = |i: u32| {
        ((a >> i & 255) as f32 * (1. - t.clamp(0., 1.)) + (b >> i & 255) as f32 * t.clamp(0., 1.))
            .round() as u32
    };
    f(16) << 16 | f(8) << 8 | f(0)
}

fn inside(x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    let dx = (x.abs() - w + r).max(0.);
    let dy = (y.abs() - h + r).max(0.);
    dx * dx + dy * dy <= r * r
}

// Two offset prints. The back print peeks out at the left and top.
// On the front, five petals fan up from the lower edge of the frame.
fn mark(x: f32, y: f32) -> Option<u32> {
    let (u, v) = (x - 45., y - 42.);
    let (a, b) = (u * 0.9703 - v * 0.2419, u * 0.2419 + v * 0.9703);
    let back = inside(a, b, 39., 30., 10.);
    let (u, v) = (x - 56., y - 57.);
    let (a, b) = (u * 0.9962 + v * 0.0872, -u * 0.0872 + v * 0.9962);
    if inside(a, b, 39., 32., 10.) {
        if !inside(a, b, 32., 25., 5.) {
            let t = (a + b + 63.) / 126.;
            return Some(if t < 0.5 {
                mix(0x69f0fc, 0x388dff, t * 2.)
            } else {
                mix(0x388dff, 0x9f53ff, t * 2. - 1.)
            });
        }
        let (x, y) = (a + 4., 30. - b);
        for (angle, length, width, tip, base) in [
            (86f32, 48., 10., 0xffdb62, 0xff526c),
            (48., 45., 10., 0xff9abe, 0xef458a),
            (129., 41., 10., 0x44ffe0, 0x0295c3),
            (8., 43., 9., 0xbe99ff, 0x6244fd),
            (171., 39., 9., 0x59dfff, 0x316ced),
        ] {
            let (sin, cos) = angle.to_radians().sin_cos();
            let t = (x * cos + y * sin) / length;
            let d = (x * sin - y * cos).abs();
            let r = 1. - ((t - 0.62) / 0.62).powi(2);
            if t > 0.
                && t < 1.
                && d < width * (r.min(1. - ((t - 0.62) / 0.38).max(0.).powi(2))).sqrt()
            {
                return Some(mix(base, tip, t));
            }
        }
        return Some(mix(0x151437, 0x322263, (b + 25.) / 50.));
    }
    if back {
        let c = mix(0xff496d, 0xffc64e, (x - 8.) / 67.);
        return Some(if inside(a, b, 41., 34., 12.) {
            mix(c, 0x511544, 0.66)
        } else {
            c
        });
    }
    None
}

fn dib(n: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    let stride = n.div_ceil(32) * 4;
    let mut mask = vec![0u8; n * stride];
    for k in [
        40,
        n as u32,
        2 * n as u32,
        0x00200001,
        0,
        (4 * n * n) as u32,
        0,
        0,
        0,
        0,
    ] {
        bytes.extend(k.to_le_bytes());
    }
    for row in 0..n {
        for col in 0..n {
            let mut sum = [0u32; 3];
            let mut count = 0;
            let samples = 8;
            let point = |p: usize, i: usize| {
                (p as f32 + (i as f32 + 0.5) / samples as f32) * 100. / n as f32
            };
            for j in 0..samples {
                for i in 0..samples {
                    if let Some(c) = mark(point(col, i), point(n - row - 1, j)) {
                        count += 1;
                        for (k, v) in sum.iter_mut().enumerate() {
                            *v += c >> (8 * k) & 255
                        }
                    }
                }
            }
            if count == 0 {
                mask[row * stride + col / 8] |= 128 >> (col % 8)
            }
            bytes.extend(sum.map(|s| (s / count.max(1)) as u8));
            bytes.push(((255 * count + 32) / 64) as u8);
        }
    }
    bytes.extend(mask);
    bytes
}
fn main() {
    let sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut header = vec![0u8, 0, 1, 0, sizes.len() as u8, 0];
    let mut data = Vec::new();
    for n in sizes {
        let img = dib(n);
        header.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        header.extend((img.len() as u32).to_le_bytes());
        header.extend(((6 + 16 * sizes.len() + data.len()) as u32).to_le_bytes());
        data.extend(img);
    }
    header.extend(data);
    fs::write("assets/frames.ico", header).unwrap();
}
