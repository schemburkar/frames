use super::*;
use std::{
    collections::VecDeque,
    mem::size_of,
    sync::{Arc, Condvar, Mutex, mpsc},
};
use windows::Win32::Graphics::Imaging::*;

pub fn kind(p: &Path) -> Option<bool> {
    match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "jfif" | "png" | "bmp" | "tif" | "tiff" | "gif" | "webp" | "heic"
        | "heif" | "avif" | "dng" | "ico" => Some(false),
        "mp4" | "mov" | "m4v" | "avi" | "wmv" | "mkv" | "webm" | "mpg" | "mpeg" | "mts"
        | "m2ts" => Some(true),
        _ => None,
    }
}
#[derive(Clone)]
pub struct Pixels {
    pub w: i32,
    pub h: i32,
    pub data: Vec<u8>,
}
impl Pixels {
    fn new(w: u32, h: u32) -> Result<Self> {
        let n = w as u64 * h as u64;
        if n == 0 || n > 100_000_000 {
            return Err(E_INVALIDARG.into());
        }
        let mut data = Vec::new();
        data.try_reserve_exact(n as usize * 4)
            .map_err(|_| Error::from(E_OUTOFMEMORY))?;
        data.resize(n as usize * 4, 0);
        Ok(Self {
            w: w as _,
            h: h as _,
            data,
        })
    }
    pub fn info(&self) -> BITMAPINFO {
        BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: self.w,
                biHeight: -self.h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        }
    }
}
unsafe fn embedded_profile(
    factory: &IWICImagingFactory,
    frame: &IWICBitmapFrameDecode,
) -> Option<moxcms::ColorProfile> {
    let mut contexts = [
        Some(factory.CreateColorContext().ok()?),
        Some(factory.CreateColorContext().ok()?),
    ];
    let mut count = 0;
    frame.GetColorContexts(&mut contexts, &mut count).ok()?;
    for ctx in contexts.iter().take(count as usize).flatten() {
        if ctx.GetType().ok()? != WICColorContextProfile {
            continue;
        }
        let mut size = 0;
        let mut buf = [0; 4096];
        let _ = ctx.GetProfileBytes(&mut buf, &mut size);
        if size == 0 || size > 4_194_304 {
            continue;
        }
        let mut large;
        let data = if size as usize <= buf.len() {
            &buf[..size as usize]
        } else {
            large = vec![0; size as usize];
            ctx.GetProfileBytes(&mut large, &mut size).ok()?;
            &large[..]
        };
        if let Ok(profile) = moxcms::ColorProfile::new_from_slice(data) {
            return Some(profile);
        }
    }
    None
}
impl Pixels {
    pub fn scaled(&self, w: i32, h: i32) -> Option<Self> {
        use fast_image_resize::{
            FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
            images::{Image, ImageRef},
        };
        let mut out = Self::new(w as _, h as _).ok()?;
        let from = ImageRef::new(self.w as _, self.h as _, &self.data, PixelType::U8x4).ok()?;
        let mut dst = Image::from_slice_u8(w as _, h as _, &mut out.data, PixelType::U8x4).ok()?;
        let opts = ResizeOptions::new()
            .use_alpha(false)
            .resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
        Resizer::new().resize(&from, &mut dst, &opts).ok()?;
        Some(out)
    }
}
pub unsafe fn decode(p: &Path, thumb: bool) -> Result<Pixels> {
    decode_inner(p, thumb, true)
}
unsafe fn decode_inner(p: &Path, thumb: bool, manage: bool) -> Result<Pixels> {
    let factory: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let frame = factory
        .CreateDecoderFromFilename(
            &HSTRING::from(p),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?
        .GetFrame(0)?;
    let mut src: IWICBitmapSource = frame.cast()?;
    if let Ok(reader) = frame.GetMetadataQueryReader() {
        for key in [w!("/app1/ifd/{ushort=274}"), w!("/ifd/{ushort=274}")] {
            let mut v = PROPVARIANT::default();
            if reader.GetMetadataByName(key, &mut v).is_ok() {
                let o = PropVariantToInt64(&v).unwrap_or(1);
                let _ = PropVariantClear(&mut v);
                let transform = match o {
                    2 => 8,
                    3 => 2,
                    4 => 16,
                    5 => 9,
                    6 => 1,
                    7 => 17,
                    8 => 3,
                    _ => 0,
                };
                if transform != 0 {
                    let flip = factory.CreateBitmapFlipRotator()?;
                    flip.Initialize(&src, WICBitmapTransformOptions(transform))?;
                    src = flip.cast()?;
                }
                break;
            }
        }
    }
    let (mut width, mut height) = (0, 0);
    src.GetSize(&mut width, &mut height)?;
    if thumb && width.max(height) > 360 {
        let scale = 360. / width.max(height) as f64;
        width = ((width as f64 * scale) as u32).max(1);
        height = ((height as f64 * scale) as u32).max(1);
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&src, width, height, WICBitmapInterpolationModeFant)?;
        src = scaler.cast()?;
    }
    let mut out = Pixels::new(width, height)?;
    let transform = embedded_profile(&factory, &frame).and_then(|profile| {
        profile
            .create_in_place_transform_8bit(
                moxcms::Layout::Rgba,
                &moxcms::ColorProfile::new_srgb(),
                Default::default(),
            )
            .ok()
    });
    if let Some(t) = transform.filter(|_| manage) {
        WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &src)?.CopyPixels(
            std::ptr::null(),
            width * 4,
            &mut out.data,
        )?;
        // Independent rows use the same ICC transform. Keep small images single-threaded.
        let lanes = if out.data.len() >= 8 * 1024 * 1024 {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
        } else {
            1
        };
        let chunk = (out.data.len() / 4).div_ceil(lanes) * 4;
        std::thread::scope(|scope| -> Result<()> {
            let convert = |pixels: &mut [u8]| -> Result<()> {
                t.transform(pixels).map_err(|_| Error::from(E_FAIL))?;
                for p in pixels.chunks_exact_mut(4) {
                    p.swap(0, 2);
                    if p[3] != 255 {
                        for j in 0..3 {
                            p[j] = ((p[j] as u16 * p[3] as u16 + 127) / 255) as u8
                        }
                    }
                }
                Ok(())
            };
            let (first, rest) = out.data.split_at_mut(chunk);
            let other: Vec<_> = rest
                .chunks_mut(chunk)
                .map(|part| scope.spawn(move || convert(part)))
                .collect();
            convert(first)?;
            for task in other {
                task.join().map_err(|_| Error::from(E_FAIL))??
            }
            Ok(())
        })?;
    } else {
        WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &src)?.CopyPixels(
            std::ptr::null(),
            width * 4,
            &mut out.data,
        )?;
    }
    Ok(out)
}
unsafe fn thumbnail(p: &Path, cached: bool) -> Result<Pixels> {
    let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(p), None)?;
    let b = item.GetImage(
        SIZE { cx: 320, cy: 320 },
        SIIGBF_THUMBNAILONLY
            | if cached {
                SIIGBF_INCACHEONLY
            } else {
                SIIGBF(0)
            },
    )?;
    let mut bm = BITMAP::default();
    GetObjectW(
        b.into(),
        size_of::<BITMAP>() as _,
        Some((&raw mut bm).cast()),
    );
    let result = Pixels::new(bm.bmWidth as _, bm.bmHeight as _).and_then(|mut pix| {
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            dc,
            b,
            0,
            pix.h as _,
            Some(pix.data.as_mut_ptr().cast()),
            &mut pix.info(),
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        if lines == pix.h {
            Ok(pix)
        } else {
            Err(E_FAIL.into())
        }
    });
    let _ = DeleteObject(b.into());
    result
}
fn online_only(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    // OFFLINE, RECALL_ON_OPEN or RECALL_ON_DATA_ACCESS
    path.metadata()
        .is_ok_and(|m| m.file_attributes() & 0x441000 != 0)
}
pub enum Event {
    Preview(u64, Pixels),
    Scaled(u64, Pixels),
    Scan(u64, Vec<(PathBuf, u64, u64)>, usize),
    Photo(u64, Result<Pixels>),
    Thumb(u64, PathBuf, Option<Pixels>),
}
// The decoder owns one speculative frame. A fresh stat on a cache hit keeps
// edits visible. The UI thread never touches the file or waits on the cache.
struct Prepared {
    path: PathBuf,
    modified: std::time::SystemTime,
    size: u64,
    pixels: Pixels,
}
fn local_stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    use std::os::windows::fs::MetadataExt;
    let root = path.ancestors().last()?;
    if !root.has_root()
        || unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(&HSTRING::from(root)) } != 3
    {
        return None;
    }
    let m = path.metadata().ok()?;
    if m.file_attributes() & 0x441400 != 0 || m.len() > 24 * 1024 * 1024 {
        return None;
    }
    Some((m.modified().ok()?, m.len()))
}
type Jobs = Arc<(Mutex<VecDeque<(u64, PathBuf, bool)>>, Condvar)>;
fn enqueue(jobs: &Jobs, id: u64, paths: Vec<PathBuf>) {
    let mut q = jobs.0.lock().unwrap();
    q.clear();
    q.extend(paths.into_iter().map(|p| (id, p, false)));
    if !q.is_empty() {
        jobs.1.notify_all()
    }
}
type ScaleJob = (u64, Arc<Pixels>, i32, i32);
pub struct Pool {
    scale: Arc<(Mutex<Option<ScaleJob>>, Condvar)>,
    current: Arc<std::sync::atomic::AtomicU64>,
    big: Jobs,
    preview: Jobs,
    small: Jobs,
    pub rx: mpsc::Receiver<Event>,
    tx: mpsc::Sender<Event>,
    window: usize,
    pub scan_id: Arc<std::sync::atomic::AtomicU64>,
}
impl Pool {
    pub fn new(hwnd: HWND) -> Self {
        let (tx, rx) = mpsc::channel();
        let window = hwnd.0 as usize;
        let pool = Self {
            scale: Default::default(),
            current: Default::default(),
            big: Default::default(),
            preview: Default::default(),
            small: Default::default(),
            rx,
            tx,
            window,
            scan_id: Default::default(),
        };
        let scale = pool.scale.clone();
        let send = pool.tx.clone();
        std::thread::spawn(move || {
            loop {
                let (id, pix, w, h) = {
                    let mut q = scale.0.lock().unwrap();
                    while q.is_none() {
                        q = scale.1.wait(q).unwrap()
                    }
                    q.take().unwrap()
                };
                if let Some(img) = pix.scaled(w, h) {
                    if send.send(Event::Scaled(id, img)).is_err() {
                        break;
                    }
                    unsafe { wake(window) }
                }
            }
        });
        for (thumb, preview) in [(false, false), (false, true), (true, false), (true, false)] {
            let jobs = if preview {
                pool.preview.clone()
            } else if thumb {
                pool.small.clone()
            } else {
                pool.big.clone()
            };
            let current = pool.current.clone();
            let sender = pool.tx.clone();
            std::thread::spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let mut ready: Option<Prepared> = None;
                loop {
                    let (id, path, speculative) = {
                        let mut q = jobs.0.lock().unwrap();
                        while q.is_empty() {
                            q = jobs.1.wait(q).unwrap()
                        }
                        q.pop_front().unwrap()
                    };
                    if speculative {
                        if current.load(std::sync::atomic::Ordering::Acquire) != id {
                            continue;
                        }
                        let Some((modified, size)) = local_stamp(&path) else {
                            continue;
                        };
                        if ready.as_ref().is_some_and(|r| {
                            r.path == path && r.modified == modified && r.size == size
                        }) {
                            continue;
                        }
                        ready = None;
                        if let Ok(pixels) = loader::load(&path, id, &current) {
                            if pixels.data.len() <= 96 * 1024 * 1024 {
                                ready = Some(Prepared {
                                    path,
                                    modified,
                                    size,
                                    pixels,
                                });
                            }
                        }
                        continue;
                    }
                    let event = if preview {
                        let Ok(img) = thumbnail(&path, true) else {
                            continue;
                        };
                        Event::Preview(id, img)
                    } else if thumb {
                        let pix = if online_only(&path) {
                            thumbnail(&path, true).ok()
                        } else {
                            thumbnail(&path, false)
                                .or_else(|_| decode(&path, true))
                                .ok()
                        };
                        Event::Thumb(id, path, pix)
                    } else {
                        if let Some(r) = ready.take().filter(|r| {
                            r.path == path && local_stamp(&path) == Some((r.modified, r.size))
                        }) {
                            if sender.send(Event::Photo(id, Ok(r.pixels))).is_err() {
                                break;
                            }
                            wake(window);
                            continue;
                        }
                        // A faulty decoder must not take down the worker for subsequent photos.
                        let result = std::panic::catch_unwind(|| loader::load(&path, id, &current))
                            .unwrap_or_else(|_| Err(E_FAIL.into()));
                        Event::Photo(id, result)
                    };
                    if sender.send(event).is_err() {
                        break;
                    }
                    wake(window)
                }
            });
        }
        pool
    }
    pub fn prepare(&self, id: u64, path: &Path) {
        let mut q = self.big.0.lock().unwrap();
        if q.is_empty() && kind(path) == Some(false) {
            q.push_back((id, path.to_owned(), true));
            self.big.1.notify_one();
        }
    }
    pub fn scale(&self, id: u64, pix: Arc<Pixels>, w: i32, h: i32) {
        *self.scale.0.lock().unwrap() = Some((id, pix, w, h));
        self.scale.1.notify_one();
    }
    pub fn replace(&self, thumb: bool, id: u64, paths: Vec<PathBuf>) {
        if thumb {
            enqueue(&self.small, id, paths);
        } else {
            self.open(id, paths.into_iter().next(), false)
        }
    }
    pub fn open(&self, id: u64, path: Option<PathBuf>, cached: bool) {
        self.current.store(id, std::sync::atomic::Ordering::Release);
        // Never wait for the shell to start decoding the source.
        enqueue(&self.big, id, path.clone().into_iter().collect());
        enqueue(
            &self.preview,
            id,
            path.filter(|_| !cached).into_iter().collect(),
        );
    }
    pub fn scan(&self, id: u64, roots: Vec<PathBuf>, deep: bool, excluded: Vec<PathBuf>) {
        use std::sync::atomic::Ordering::Relaxed;
        let (tx, window, token) = (self.tx.clone(), self.window, self.scan_id.clone());
        token.store(id, Relaxed);
        std::thread::spawn(move || {
            let mut stack = roots;
            let mut seen: std::collections::HashSet<_> =
                excluded.iter().map(|p| path_key(p)).collect();
            let mut files = Vec::new();
            let mut errors = 0;
            while let Some(p) = stack.pop() {
                if !seen.insert(path_key(&p)) {
                    continue;
                }
                let Ok(entries) = std::fs::read_dir(p) else {
                    errors += 1;
                    continue;
                };
                for entry in entries.flatten() {
                    if token.load(Relaxed) != id {
                        return;
                    }
                    let Ok(t) = entry.file_type() else { continue };
                    if t.is_file() && kind(&entry.path()).is_some() {
                        use std::os::windows::fs::MetadataExt;
                        let (time, bytes) = entry
                            .metadata()
                            .map(|m| (m.last_write_time(), m.len()))
                            .unwrap_or_default();
                        files.push((entry.path(), time, bytes))
                    } else if deep && t.is_dir() && !t.is_symlink() {
                        stack.push(entry.path())
                    }
                }
            }
            files.sort_unstable();
            files.dedup();
            let _ = tx.send(Event::Scan(id, files, errors));
            unsafe { wake(window) }
        });
    }
}
unsafe fn wake(window: usize) {
    let _ = PostMessageW(Some(HWND(window as _)), WM_APP + 1, WPARAM(0), LPARAM(0));
}

#[test]
#[ignore = "requires FRAMES_TEST_IMAGE pointing to an ICC RGB image"]
fn probe_color() {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let path = PathBuf::from(std::env::var_os("FRAMES_TEST_IMAGE").unwrap());
        let sample = |managed| {
            let p = decode_inner(&path, false, managed).unwrap();
            p.data
                .chunks_exact(4)
                .step_by(997)
                .flat_map(|v| [v[2], v[1], v[0]])
                .collect::<Vec<_>>()
        };
        let raw = sample(false);
        let rgb = sample(true);
        assert!(raw != rgb, "no change from ICC conversion");
        if std::env::var_os("FRAMES_REFERENCE").is_some() {
            use std::io::Write;
            let mut child =
                std::process::Command::new(std::env::var_os("FRAMES_REFERENCE").unwrap())
                    .arg("-c")
                    .arg(
                        r#"
import io, sys
from PIL import Image,ImageCms
b=open(sys.argv[1],'rb').read()
i=b.index(b'acsp')-36
icc=ImageCms.ImageCmsProfile(io.BytesIO(b[i:i+int.from_bytes(b[i:i+4],'big')]))
data=sys.stdin.buffer.read()
n=len(data)//2
src=Image.frombytes('RGB',(n//3,1),data[:n])
ref=ImageCms.profileToProfile(src,icc,ImageCms.createProfile('sRGB')).tobytes()
def report(title,test):
 diff=sorted(abs(a-b) for a,b in zip(ref,test))
 print(title,'mean',sum(diff)/n,'p99',diff[int(.99*n)],'max',max(diff))
 return sum(diff)/n
print(ImageCms.getProfileName(icc).strip(),n//3,'pixels')
report('before',data[:n])
assert report('after',data[n:])<1.0
"#,
                    )
                    .arg(&path)
                    .stdin(std::process::Stdio::piped())
                    .spawn()
                    .unwrap();
            let mut pipe = child.stdin.take().unwrap();
            pipe.write_all(&raw).unwrap();
            pipe.write_all(&rgb).unwrap();
            drop(pipe);
            assert!(child.wait().unwrap().success())
        }
        CoUninitialize();
    }
}
