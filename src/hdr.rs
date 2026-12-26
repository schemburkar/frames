//! Gain-map reconstruction in linear light and FP16 scRGB output.
use super::*;
use std::sync::{Arc, mpsc};
use windows::Win32::{
    Devices::Display::*,
    Graphics::{
        Direct3D::*,
        Direct3D11::*,
        Dxgi::{Common::*, *},
    },
};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Display {
    white: f32,
    peak: f32,
}

unsafe fn white_level(name: &[u16; 32]) -> Option<f32> {
    let (mut np, mut nm) = (0, 0);
    GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm)
        .ok()
        .ok()?;
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as _];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as _];
    QueryDisplayConfig(
        QDC_ONLY_ACTIVE_PATHS,
        &mut np,
        paths.as_mut_ptr(),
        &mut nm,
        modes.as_mut_ptr(),
        None,
    )
    .ok()
    .ok()?;
    for p in paths.iter().take(np as _) {
        let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as _,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            },
            ..Default::default()
        };
        if DisplayConfigGetDeviceInfo(&mut s.header) != 0 || s.viewGdiDeviceName != *name {
            continue;
        }
        let mut target = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as _,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            },
            ..Default::default()
        };
        if DisplayConfigGetDeviceInfo(&mut target.header) == 0 {
            return Some((target.SDRWhiteLevel as f32 / 1000.).clamp(1., 10.));
        }
    }
    None
}
unsafe fn monitor(h: HWND) -> Option<DXGI_OUTPUT_DESC1> {
    let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
    let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
    for i in 0..32 {
        let Ok(adapter) = factory.EnumAdapters1(i) else {
            break;
        };
        for j in 0..32 {
            let Ok(output) = adapter.EnumOutputs(j) else {
                break;
            };
            if let Ok(desc) = output.cast::<IDXGIOutput6>().and_then(|o| o.GetDesc1()) {
                if desc.Monitor == mon {
                    return Some(desc);
                }
            }
        }
    }
    None
}
unsafe fn display(h: HWND) -> Option<Display> {
    let desc = monitor(h)?;
    if desc.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
        return None;
    }
    let white = white_level(&desc.DeviceName).unwrap_or(2.5);
    Some(Display {
        white,
        peak: if desc.MaxLuminance > 0. {
            (desc.MaxLuminance / 80.).max(white)
        } else {
            white * 4.
        },
    })
}

struct Surface {
    swap: IDXGISwapChain3,
    ctx: ID3D11DeviceContext,
    size: (u32, u32),
}
impl Surface {
    unsafe fn new(h: HWND, w: u32, height: u32) -> Result<Self> {
        let (mut device, mut ctx) = (None, None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
        let device = device.ok_or(Error::from(E_FAIL))?;
        let factory: IDXGIFactory2 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: height,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Scaling: DXGI_SCALING_STRETCH,
            ..Default::default()
        };
        let swap: IDXGISwapChain3 = factory
            .CreateSwapChainForHwnd(&device, h, &desc, None, None)?
            .cast()?;
        factory.MakeWindowAssociation(h, DXGI_MWA_NO_ALT_ENTER)?;
        swap.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709)?;
        Ok(Self {
            swap,
            ctx: ctx.ok_or(Error::from(E_FAIL))?,
            size: (w, height),
        })
    }
    unsafe fn present(&mut self, w: u32, h: u32, data: &[[u16; 4]]) -> Result<()> {
        if data.len() != w as usize * h as usize {
            return Err(E_INVALIDARG.into());
        }
        if self.size != (w, h) {
            self.swap
                .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            self.size = (w, h)
        }
        let buffer: ID3D11Texture2D = self.swap.GetBuffer(0)?;
        self.ctx
            .UpdateSubresource(&buffer, 0, None, data.as_ptr().cast(), w * 8, 0);
        self.swap.Present(0, DXGI_PRESENT(0)).ok()
    }
}

enum Gain {
    Heif(heifer::GainMap),
    Jpeg {
        meta: ultrahdr_rs::GainMapMetadata,
        w: u32,
        h: u32,
        rgb: Vec<u8>,
    },
}
fn gain(path: &Path) -> Option<Gain> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    if !matches!(ext.as_str(), "heic" | "heif" | "jpeg" | "jpg" | "jfif") {
        return None;
    }
    if path.metadata().ok()?.len() > 256 * 1024 * 1024 {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    if matches!(ext.as_str(), "heic" | "heif") {
        return heifer::read_gain_map(&data)
            .ok()
            .flatten()
            .filter(|m| m.headroom > 1. && m.width > 0 && m.height > 0)
            .map(Gain::Heif);
    }
    jpeg_gain(&data)
}
fn jpeg_gain(data: &[u8]) -> Option<Gain> {
    let image = ultrahdr_rs::Decoder::new(data).ok()?;
    let meta = image.metadata()?.clone();
    if meta.backward_direction || meta.alternate_hdr_headroom <= meta.base_hdr_headroom {
        return None;
    }
    use zune_jpeg::{JpegDecoder, zune_core::bytestream::ZCursor};
    let mut decoder = JpegDecoder::new(ZCursor::new(image.gainmap_jpeg()?));
    decoder.decode_headers().ok()?;
    let info = decoder.info()?;
    let (w, h) = (info.width as u32, info.height as u32);
    if w as u64 * h as u64 > 32_000_000 || w == 0 || h == 0 {
        return None;
    }
    let mut rgb = decoder.decode().ok()?;
    if rgb.len() == (w * h) as usize {
        rgb = rgb.into_iter().flat_map(|p| [p; 3]).collect()
    }
    if rgb.len() != (w * h * 3) as usize {
        return None;
    }
    let mut main = JpegDecoder::new(ZCursor::new(data));
    main.decode_headers().ok()?;
    let orientation = main
        .exif()
        .and_then(|v| loader::orientation(v))
        .unwrap_or(1);
    let (w, h, rgb) = loader::oriented::<3>(w, h, rgb, orientation);
    Some(Gain::Jpeg { meta, w, h, rgb })
}

#[derive(Clone, Copy, PartialEq)]
struct Area {
    left: i32,
    top: i32,
    w: i32,
    h: i32,
    dx: i32,
    dy: i32,
    dw: i32,
    dh: i32,
}
impl Area {
    fn visible(Box2(x, y, dw, dh): Box2, Box2(l, t, w, h): Box2) -> Option<Self> {
        let left = x.max(l);
        let top = y.max(t);
        let w = (x + dw).min(l + w) - left;
        let h = (y + dh).min(t + h) - top;
        (w > 0 && h > 0 && w as i64 * h as i64 <= 34_000_000).then_some(Self {
            left,
            top,
            w,
            h,
            dx: left - x,
            dy: top - y,
            dw,
            dh,
        })
    }
}
fn linear(v: usize) -> f32 {
    let s = v as f32 / 255.;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}
fn render(p: &Pixels, area: Area, display: Display, gain: &Gain) -> Vec<[u16; 4]> {
    let lut: [f32; 256] = std::array::from_fn(linear);
    let boost = display.peak / display.white;
    let mut table = [[0f32; 256]; 3];
    let (mut base, mut alt) = ([0.; 3], [0.; 3]);
    if let Gain::Jpeg { meta, .. } = gain {
        let weight = ((boost.log2() as f64 - meta.base_hdr_headroom)
            / (meta.alternate_hdr_headroom - meta.base_hdr_headroom))
            .clamp(0., 1.);
        for c in 0..3 {
            base[c] = meta.base_offset[c] as f32;
            alt[c] = meta.alternate_offset[c] as f32;
            for i in 0..256 {
                let val = (i as f64 / 255.).powf(1. / meta.gamma[c]);
                table[c][i] = ((meta.gain_map_min[c]
                    + (meta.gain_map_max[c] - meta.gain_map_min[c]) * val)
                    * weight)
                    .exp2() as f32;
            }
        }
    }
    let coord = |v: i32, extent: i32, n: i32| {
        (((v as i64 * 2 + 1) * n as i64) / (2 * extent as i64)) as usize
    };
    let mut out = Vec::with_capacity((area.w * area.h) as usize);
    for row in 0..area.h {
        let y = area.dy + row;
        let iy = coord(y, area.dh, p.h) * p.w as usize;
        for col in 0..area.w {
            let x = area.dx + col;
            let idx = (iy + coord(x, area.dw, p.w)) * 4;
            let mul = match gain {
                Gain::Heif(g) => {
                    [1. + (g.headroom.min(boost) - 1.)
                        * g.sample(x as _, y as _, area.dw as _, area.dh as _);
                        3]
                }
                Gain::Jpeg { w, h, rgb, .. } => {
                    let sample = |v: i32, d: i32, n: u32| {
                        let pos = ((v as f32 + 0.5) * n as f32 / d as f32 - 0.5)
                            .clamp(0., (n - 1) as f32);
                        let i = pos as usize;
                        (i, (i + 1).min(n as usize - 1), pos - i as f32)
                    };
                    let (x0, x1, fx) = sample(x, area.dw, *w);
                    let (y0, y1, fy) = sample(y, area.dh, *h);
                    std::array::from_fn(|c| {
                        let at = |x: usize, y: usize| rgb[(y * *w as usize + x) * 3 + c] as f32;
                        let row = |j| at(x0, j) * (1. - fx) + at(x1, j) * fx;
                        let v = row(y0) * (1. - fy) + row(y1) * fy;
                        table[c][v.round() as usize]
                    })
                }
            };
            let mut pixel = [0x3c00u16; 4];
            for c in 0..3 {
                let v = ((lut[p.data[idx + 2 - c] as usize] + base[c]) * mul[c] - alt[c])
                    * display.white;
                pixel[c] = half::f16::from_f32(v.clamp(0., display.peak)).to_bits();
            }
            out.push(pixel);
        }
    }
    out
}

struct Request {
    serial: u64,
    version: u64,
    path: PathBuf,
    src: Arc<Pixels>,
    area: Area,
    display: Display,
}
enum Job {
    Render(Request),
    Clear,
}
struct Output {
    version: u64,
    data: Option<Vec<[u16; 4]>>,
}
pub struct Panel {
    hwnd: HWND,
    window: HWND,
    monitor: HMONITOR,
    display: Option<Display>,
    surface: Option<Surface>,
    tx: mpsc::Sender<Job>,
    rx: mpsc::Receiver<Output>,
    version: u64,
    area: Option<Area>,
    unsupported: bool,
    pub active: bool,
    pub enabled: bool,
}
impl Panel {
    pub unsafe fn new(window: HWND) -> Result<Self> {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WS_DISABLED | WS_CHILD,
            0,
            0,
            1,
            1,
            Some(window),
            None,
            None,
            None,
        )?;
        let (tx, jobs) = mpsc::channel();
        let (done, rx) = mpsc::channel();
        let addr = window.0 as usize;
        std::thread::spawn(move || {
            let mut cached = None;
            let mut serial = None;
            while let Ok(first) = jobs.recv() {
                let Job::Render(r) = jobs.try_iter().last().unwrap_or(first) else {
                    cached = None;
                    serial = None;
                    continue;
                };
                let data = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if serial != Some(r.serial) {
                        cached = gain(&r.path);
                        serial = Some(r.serial)
                    }
                    cached
                        .as_ref()
                        .map(|g| render(&r.src, r.area, r.display, g))
                }))
                .ok()
                .flatten();
                if done
                    .send(Output {
                        version: r.version,
                        data,
                    })
                    .is_err()
                {
                    break;
                }
                let _ = unsafe {
                    PostMessageW(Some(HWND(addr as _)), WM_APP + 4, WPARAM(0), LPARAM(0))
                };
            }
        });
        Ok(Self {
            hwnd,
            window,
            monitor: HMONITOR::default(),
            display: None,
            surface: None,
            tx,
            rx,
            version: 0,
            area: None,
            unsupported: false,
            active: false,
            enabled: true,
        })
    }
    pub unsafe fn refresh(&mut self, force: bool) {
        let mon = MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST);
        if force || self.monitor != mon {
            self.clear();
            self.monitor = mon;
            self.display = display(self.window);
            self.surface = None;
            InvalidateRect(Some(self.window), None, false);
        }
    }
    pub unsafe fn hide(&mut self) {
        if self.active {
            ShowWindow(self.hwnd, SW_HIDE);
        }
        self.active = false;
        self.area = None;
        self.version += 1;
    }
    pub unsafe fn clear(&mut self) {
        self.hide();
        self.unsupported = false;
        let _ = self.tx.send(Job::Clear);
    }
    pub unsafe fn update(
        &mut self,
        serial: u64,
        path: &Path,
        src: &Arc<Pixels>,
        dest: Box2,
        view: Box2,
    ) {
        let Some(display) = self.display else { return };
        if self.unsupported || !self.enabled {
            return;
        }
        let Some(area) = Area::visible(dest, view) else {
            self.hide();
            return;
        };
        if self.area == Some(area) {
            return;
        }
        self.hide();
        self.area = Some(area);
        let _ = self.tx.send(Job::Render(Request {
            serial,
            version: self.version,
            path: path.to_owned(),
            src: src.clone(),
            area,
            display,
        }));
    }
    pub unsafe fn receive(&mut self) {
        while let Ok(result) = self.rx.try_recv() {
            if self.version != result.version {
                continue;
            }
            let Some(a) = self.area else { continue };
            let Some(data) = result.data else {
                self.unsupported = true;
                continue;
            };
            let (w, h) = (a.w as u32, a.h as u32);
            MoveWindow(self.hwnd, a.left, a.top, a.w, a.h, false);
            if self.surface.is_none() {
                self.surface = Surface::new(self.hwnd, w, h).ok()
            }
            if let Some(surface) = &mut self.surface {
                if surface.present(w, h, &data).is_ok() {
                    ShowWindow(self.hwnd, SW_SHOWNA);
                    self.active = true;
                    InvalidateRect(Some(self.window), None, false);
                    continue;
                }
            }
            self.surface = None;
            self.unsupported = true;
            self.hide()
        }
    }
    pub fn available(&self) -> bool {
        self.display.is_some()
    }
}

#[test]
#[ignore = "verify HEIC gain reconstruction and FP16 presentation"]
fn hdr_probe() {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            768,
            1024,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        if let Some(d) = monitor(h) {
            println!(
                "DXGI color space {:?}, peak {} nits, active HDR {:?}",
                d.ColorSpace,
                d.MaxLuminance,
                display(h)
            );
        }
        let path = PathBuf::from(std::env::var_os("FRAMES_TEST_IMAGE").unwrap());
        let t = Instant::now();
        let gain = gain(&path).expect("missing gain map");
        if let Gain::Heif(g) = &gain {
            println!(
                "gain {}x{} headroom {} decode {:?}",
                g.width,
                g.height,
                g.headroom,
                t.elapsed()
            )
        }
        let base = decode(&path, false).unwrap().scaled(768, 1024).unwrap();
        let rect = Box2(0, 0, 768, 1024);
        let data = render(
            &base,
            Area::visible(rect, rect).unwrap(),
            Display {
                white: 1.,
                peak: 6.,
            },
            &gain,
        );
        let peak = data
            .iter()
            .flat_map(|v| v[..3].iter())
            .map(|&v| half::f16::from_bits(v).to_f32())
            .fold(0., f32::max);
        println!("HDR peak relative to white {peak}");
        assert!(peak > 1. && peak <= 6.);
        let mut surface = Surface::new(h, 768, 1024).unwrap();
        surface.present(768, 1024, &data).unwrap();
        drop(surface);
        DestroyWindow(h).unwrap();
        CoUninitialize();
    }
}

#[test]
#[ignore = "requires FRAMES_TEST_IMAGE JPEG"]
fn ultra_jpeg() {
    use ultrahdr_rs::*;
    let bytes = std::fs::read(std::env::var_os("FRAMES_TEST_IMAGE").unwrap()).unwrap();
    assert!(jpeg_gain(&bytes).is_none());
    let mut meta = GainMapMetadata::default();
    meta.gain_map_max = [2.; 3];
    meta.alternate_hdr_headroom = 2.;
    let joined = encode_ultrahdr(&bytes, &bytes, &meta, ColorGamut::DisplayP3).unwrap();
    let g = jpeg_gain(&joined).expect("Ultra HDR gain data");
    let rect = Box2(0, 0, 64, 48);
    let whites = Pixels {
        w: 64,
        h: 48,
        data: vec![255; 64 * 48 * 4],
    };
    let data = render(
        &whites,
        Area::visible(rect, rect).unwrap(),
        Display {
            white: 1.,
            peak: 4.,
        },
        &g,
    );
    assert!(data.iter().any(|v| v[0] > 0x3c00));
    assert!(data.iter().all(|v| v[0] <= 0x4400));
}
