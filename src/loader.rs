//! A bad codec or a blocked cloud read must not hold the next selection hostage.
use super::*;
use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
pub fn worker(mode: &std::ffi::OsStr, path: &Path) -> bool {
    let mut out = std::io::stdout().lock();
    let result = if mode == "--frames-jpeg" {
        jpeg(path)
    } else {
        unsafe { decode(path, false).ok() }
    };
    let Some(p) = result else { return false };
    out.write_all(&p.w.to_le_bytes())
        .and_then(|_| out.write_all(&p.h.to_le_bytes()))
        .and_then(|_| out.write_all(&p.data))
        .and_then(|_| out.flush())
        .is_ok()
}
fn jpeg(path: &Path) -> Option<Pixels> {
    use zune_jpeg::{
        JpegDecoder,
        zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
    };
    let bytes = std::fs::read(path).ok()?;
    let opt = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(&bytes), opt);
    decoder.decode_headers().ok()?;
    let info = decoder.info()?;
    let (w, h) = (info.width as i32, info.height as i32);
    if w as i64 * h as i64 > 100_000_000 {
        return None;
    }
    let mut data = decoder.decode().ok()?;
    if data.len() != w as usize * h as usize * 4 {
        return None;
    }
    if let Some(t) = decoder
        .icc_profile()
        .and_then(|b| moxcms::ColorProfile::new_from_slice(&b).ok())
        .and_then(|p| {
            p.create_in_place_transform_8bit(
                moxcms::Layout::Rgba,
                &moxcms::ColorProfile::new_srgb(),
                Default::default(),
            )
            .ok()
        })
    {
        t.transform(&mut data).ok()?;
    }
    for pix in data.chunks_exact_mut(4) {
        pix.swap(0, 2)
    }
    let o = decoder.exif().and_then(|v| orientation(v)).unwrap_or(1);
    let (w, h, data) = oriented::<4>(w as _, h as _, data, o);
    Some(Pixels {
        w: w as _,
        h: h as _,
        data,
    })
}
fn read_frame(mut pipe: std::process::ChildStdout) -> Option<Pixels> {
    let mut size = [0; 8];
    pipe.read_exact(&mut size).ok()?;
    let w = i32::from_le_bytes(size[..4].try_into().ok()?);
    let h = i32::from_le_bytes(size[4..].try_into().ok()?);
    if w <= 0 || h <= 0 || w as i64 * h as i64 > 100_000_000 {
        return None;
    }
    let mut data = vec![0; w as usize * h as usize * 4];
    pipe.read_exact(&mut data).ok()?;
    Some(Pixels { w, h, data })
}
fn run(path: &Path, mode: &str, id: u64, current: &AtomicU64, limit: Duration) -> Option<Pixels> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(test)]
    let exe = exe.parent()?.parent()?.join("frames.exe");
    let mut child = Command::new(exe)
        .args([mode])
        .arg(path)
        .creation_flags(0x08000000)
        .stdout(Stdio::piped())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let pipe = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(read_frame(pipe));
    });
    let start = Instant::now();
    let frame = loop {
        if current.load(Ordering::Acquire) != id || start.elapsed() > limit {
            break None;
        }
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(p) => break p,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break None,
            Err(_) => {}
        }
    };
    // Only this request's private decoder is disposable. Even codec shutdown can hang.
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
    }
    // TerminateProcess is asynchronous. A blocked device may not return
    // immediately, so don't wait on cleanup before accepting the next job.
    frame
}
pub fn load(path: &Path, id: u64, current: &AtomicU64) -> Result<Pixels> {
    if current.load(Ordering::Acquire) != id {
        return Err(E_ABORT.into());
    }
    let is_jpeg = matches!(
        path.extension()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .to_str(),
        Some("jpg" | "jpeg" | "jfif")
    );
    let primary = run(
        path,
        "--frames-wic",
        id,
        current,
        Duration::from_secs(if is_jpeg { 3 } else { 12 }),
    );
    primary
        .or_else(|| {
            if is_jpeg && current.load(Ordering::Acquire) == id {
                run(path, "--frames-jpeg", id, current, Duration::from_secs(5))
            } else {
                None
            }
        })
        .ok_or_else(|| E_FAIL.into())
}

// Read only the inline TIFF orientation tag in the first Exif directory.
pub fn orientation(bytes: &[u8]) -> Option<u16> {
    let b = bytes.strip_prefix(b"Exif\0\0").unwrap_or(bytes);
    let le = match b.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let short = |s: &[u8]| -> Option<u16> {
        let v = s.get(..2)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(v)
        } else {
            u16::from_be_bytes(v)
        })
    };
    let v = b.get(4..8)?.try_into().ok()?;
    let offset = if le {
        u32::from_le_bytes(v)
    } else {
        u32::from_be_bytes(v)
    };
    let dir = b.get(offset as usize..)?;
    for entry in dir.get(2..)?.chunks_exact(12).take(short(dir)? as usize) {
        if short(entry) == Some(274) && short(&entry[2..]) == Some(3) {
            return short(&entry[8..]);
        }
    }
    None
}
pub fn oriented<const N: usize>(w: u32, h: u32, data: Vec<u8>, o: u16) -> (u32, u32, Vec<u8>) {
    if !(2..=8).contains(&o) {
        return (w, h, data);
    }
    let (a, b) = if o >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0; data.len()];
    for (i, p) in data.chunks_exact(N).enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let (xx, yy) = match o {
            2 => (w - 1 - x, y),
            3 => (w - 1 - x, h - 1 - y),
            4 => (x, h - 1 - y),
            5 => (y, x),
            6 => (h - 1 - y, x),
            7 => (h - 1 - y, w - 1 - x),
            _ => (y, w - 1 - x),
        };
        let j = (yy * a + xx) as usize * N;
        out[j..j + N].copy_from_slice(p);
    }
    (a, b, out)
}

#[test]
#[ignore = "requires a release binary and FRAMES_TEST_IMAGE JPEG"]
fn recovery() {
    let p = PathBuf::from(std::env::var_os("FRAMES_TEST_IMAGE").unwrap());
    let id = AtomicU64::new(1);
    let t = Instant::now();
    assert!(run(&p, "--frames-wic", 1, &id, Duration::from_millis(1)).is_none());
    println!("Forced watchdog timeout recovered in {:?}", t.elapsed());
    let t = Instant::now();
    let decoded = run(&p, "--frames-jpeg", 1, &id, Duration::from_secs(5)).unwrap();
    println!(
        "Fallback decoded {}x{} in {:?}",
        decoded.w,
        decoded.h,
        t.elapsed()
    );
    assert_eq!((decoded.w, decoded.h), (4000, 3000));
    id.store(2, Ordering::Release);
    assert!(run(&p, "--frames-wic", 1, &id, Duration::from_secs(3)).is_none());
    assert!(load(&p, 2, &id).is_ok());
}
