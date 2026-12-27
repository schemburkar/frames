#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn, unused_must_use)]
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        Media::MediaFoundation::*,
        System::{
            Com::{StructuredStorage::*, *},
            LibraryLoader::GetModuleHandleW,
            Variant::VT_I8,
        },
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{Result, *},
};
mod hdr;
mod layout;
mod loader;
mod media;
use media::*;
mod menus;
mod ui;
const TOP: i32 = 48;
const BOTTOM: i32 = 42;
const SLIDE_TIMES: [u64; 4] = [3, 5, 10, 15];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Add,
    File,
    Root(usize),
    Remove(usize),
    All,
    Refresh,
    Filter(u8),
    Open(usize),
    Back,
    Next,
    Prev,
    Full,
    Slide,
    Fit,
    Actual,
    In,
    Out,
    Play,
    Mute,
    Seek,
    Help,
    Retry,
    Hdr,
    CloseHelp,
    Search,
    ClearSearch,
    Sort,
    View,
    Order(u8),
    Style(bool),
    Dismiss,
    Star,
    Details,
    Reveal,
    Speed,
    Sidebar,
    FoldersToggle,
}
#[derive(Clone, Copy, Default)]
struct Box2(i32, i32, i32, i32);
impl Box2 {
    fn has(self, x: i32, y: i32) -> bool {
        x >= self.0 && y >= self.1 && x < self.0 + self.2 && y < self.1 + self.3
    }
}
// Windows editions without Media Foundation should still open photos.
// Hold a single System32 module reference for the lifetime of the process:
// the player and its asynchronous callbacks can outlive the constructor.
unsafe fn video_player(path: &Path, child: HWND) -> Result<IMFPMediaPlayer> {
    use std::{ffi::c_void, sync::OnceLock};
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    type Create = unsafe extern "system" fn(
        PCWSTR,
        BOOL,
        MFP_CREATION_OPTIONS,
        *mut c_void,
        HWND,
        *mut *mut c_void,
    ) -> HRESULT;
    static CREATE: OnceLock<Option<Create>> = OnceLock::new();
    let create = CREATE
        .get_or_init(|| {
            let dll = LoadLibraryExW(w!("mfplay.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let entry = GetProcAddress(dll, s!("MFPCreateMediaPlayer"))?;
            // Matches the MFPCreateMediaPlayer ABI in windows::Win32::Media::MediaFoundation.
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                Create,
            >(entry))
        })
        .ok_or_else(|| Error::from(E_NOTIMPL))?;
    let url = HSTRING::from(path);
    let mut player = std::ptr::null_mut();
    create(
        PCWSTR(url.as_ptr()),
        true.into(),
        MFP_OPTION_NONE,
        std::ptr::null_mut(),
        child,
        &mut player,
    )
    .ok()?;
    if player.is_null() {
        return Err(E_FAIL.into());
    }
    Ok(IMFPMediaPlayer::from_raw(player))
}

struct App {
    hwnd: HWND,
    child: HWND,
    pool: Pool,
    hdr: hdr::Panel,
    folders: Folders,
    source: Option<usize>,
    temporary: Option<PathBuf>,
    files: Vec<PathBuf>,
    list: Vec<usize>,
    filter: u8,
    search: bool,
    query: String,
    sort: u8,
    menu: Option<Act>,
    tiles: bool,
    layout: layout::Layout,
    ratios: Vec<f32>,
    by_path: HashMap<PathBuf, usize>,
    stars: std::collections::BTreeSet<PathBuf>,
    info: bool,
    metadata: Vec<(u64, u64)>,
    interval: u64,
    spinner_x: i32,
    scan: u64,
    busy: bool,
    errors: usize,
    thumbs: HashMap<PathBuf, Option<Pixels>>,
    fifo: VecDeque<PathBuf>,
    bytes: usize,
    current: Option<PathBuf>,
    index: usize,
    direction: isize,
    serial: u64,
    pic: Option<std::sync::Arc<Pixels>>,
    preview: Option<Pixels>,
    scaled: Option<std::sync::Arc<Pixels>>,
    requested: (i32, i32),
    err: String,
    load_failed: bool,
    player: Option<IMFPMediaPlayer>,
    zoom: f64,
    pan: (i32, i32),
    drag: Option<(i32, i32)>,
    slide: bool,
    started: Instant,
    full: Option<WINDOWPLACEMENT>,
    help: bool,
    scroll: i32,
    max: i32,
    side_scroll: i32,
    folder_tip: Option<usize>,
    collapsed: bool,
    folders_open: bool,
    hits: Vec<(Box2, Act)>,
    hover: Option<Act>,
    scale: f64,
    view: Box2,
}
unsafe fn pictures() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let library: Result<IShellLibrary> =
        CoCreateInstance(&ShellLibrary, None, CLSCTX_INPROC_SERVER);
    if let Ok(items) = library.and_then(|lib| {
        lib.LoadLibraryFromKnownFolder(&FOLDERID_PicturesLibrary, STGM_READ.0)?;
        lib.GetFolders::<IShellItemArray>(LFF_FORCEFILESYSTEM)
    }) {
        for i in 0..items.GetCount().unwrap_or(0) {
            if let Ok(ptr) = items
                .GetItemAt(i)
                .and_then(|item| item.GetDisplayName(SIGDN_FILESYSPATH))
            {
                roots.push(PathBuf::from(std::ffi::OsString::from_wide(ptr.as_wide())));
                CoTaskMemFree(Some(ptr.0.cast()));
            }
        }
    }
    if roots.is_empty() {
        if let Ok(ptr) = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None) {
            roots.push(PathBuf::from(std::ffi::OsString::from_wide(ptr.as_wide())));
            CoTaskMemFree(Some(ptr.0.cast()));
        }
    }
    roots
}
struct Folders {
    defaults: Vec<PathBuf>,
    active: Vec<PathBuf>,
    excluded: Vec<PathBuf>,
}
fn path_key(p: &Path) -> String {
    p.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}
impl Folders {
    fn read(defaults: Vec<PathBuf>, config: &str) -> Self {
        let mut f = Self {
            defaults,
            active: vec![],
            excluded: vec![],
        };
        for p in f.defaults.clone() {
            f.add(p)
        }
        for line in config.lines().filter(|line| !line.is_empty()) {
            if let Some(path) = line.strip_prefix('!') {
                let p = PathBuf::from(path);
                f.active.retain(|v| path_key(v) != path_key(&p));
                f.excluded.push(p);
            } else {
                f.add(PathBuf::from(line))
            }
        }
        f
    }
    fn add(&mut self, p: PathBuf) {
        let key = path_key(&p);
        self.excluded.retain(|v| path_key(v) != key);
        if !self.active.iter().any(|v| path_key(v) == key) {
            self.active.push(p)
        }
    }
    fn remove(&mut self, i: usize) {
        let p = self.active.remove(i);
        if self.defaults.iter().any(|v| path_key(v) == path_key(&p))
            || self.active.iter().any(|v| p.starts_with(v))
        {
            self.excluded.push(p);
        }
    }
    fn serialize(&self) -> String {
        self.active
            .iter()
            .filter(|p| !self.defaults.iter().any(|v| path_key(v) == path_key(p)))
            .map(|p| p.to_string_lossy().into_owned())
            .chain(self.excluded.iter().map(|p| format!("!{}", p.display())))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
fn config() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Frames/folders.txt")
}
fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}
unsafe fn choose(h: HWND, folder: bool) -> Result<PathBuf> {
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    let mut flags = FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT;
    if folder {
        flags |= FOS_PICKFOLDERS
    } else {
        flags |= FOS_FILEMUSTEXIST;
        dialog.SetFileTypes(&[Common::COMDLG_FILTERSPEC{pszName:w!("Photos and videos"),pszSpec:w!("*.jpg;*.jpeg;*.jfif;*.png;*.bmp;*.gif;*.ico;*.tif;*.tiff;*.avif;*.webp;*.heic;*.heif;*.dng;*.mp4;*.avi;*.mov;*.mkv;*.m4v;*.wmv;*.webm;*.mpg;*.mpeg;*.mts;*.m2ts")}])?;
    }
    dialog.SetOptions(flags)?;
    dialog.Show(Some(h))?;
    let ptr = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
    let path = PathBuf::from(std::ffi::OsString::from_wide(ptr.as_wide()));
    CoTaskMemFree(Some(ptr.0.cast()));
    Ok(path)
}
use std::os::windows::ffi::OsStringExt;
impl App {
    unsafe fn new(hwnd: HWND) -> Result<Self> {
        let child = CreateWindowExW(
            WS_EX_TRANSPARENT,
            w!("STATIC"),
            None,
            WS_CHILD | WS_DISABLED,
            0,
            0,
            1,
            1,
            Some(hwnd),
            None,
            None,
            None,
        )?;
        let folders = Folders::read(
            pictures(),
            &std::fs::read_to_string(config()).unwrap_or_default(),
        );
        Ok(Self {
            hwnd,
            child,
            pool: Pool::new(hwnd),
            hdr: hdr::Panel::new(hwnd)?,
            folders,
            source: None,
            temporary: None,
            files: vec![],
            list: vec![],
            filter: 0,
            search: false,
            query: String::new(),
            sort: 1,
            menu: None,
            tiles: false,
            layout: Default::default(),
            ratios: vec![],
            by_path: HashMap::new(),
            info: false,
            metadata: vec![],
            interval: 3,
            spinner_x: 0,
            stars: std::fs::read_to_string(config().with_file_name("favorites.txt"))
                .unwrap_or_default()
                .lines()
                .map(PathBuf::from)
                .collect(),
            scan: 0,
            busy: false,
            errors: 0,
            thumbs: HashMap::new(),
            fifo: VecDeque::new(),
            bytes: 0,
            current: None,
            index: 0,
            direction: 1,
            serial: 0,
            pic: None,
            preview: None,
            scaled: None,
            requested: (0, 0),
            err: String::new(),
            load_failed: false,
            player: None,
            zoom: 0.,
            pan: (0, 0),
            drag: None,
            slide: false,
            started: Instant::now(),
            full: None,
            help: false,
            scroll: 0,
            max: 0,
            side_scroll: 0,
            folder_tip: None,
            collapsed: false,
            folders_open: true,
            hits: vec![],
            hover: None,
            scale: GetDpiForWindow(hwnd) as f64 / 96.,
            view: Box2::default(),
        })
    }
    fn save(&mut self) {
        let p = config();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if std::fs::write(p, self.folders.serialize()).is_err() {
            self.err = "Could not save folder list".into()
        }
    }
    unsafe fn repaint(&self) {
        InvalidateRect(Some(self.hwnd), None, false);
    }
    unsafe fn load(&mut self, p: PathBuf) {
        if kind(&p).is_some() && !p.is_dir() {
            self.temporary = p.parent().map(PathBuf::from);
            self.source = None;
            self.reload();
            self.open(p);
        } else if p.is_dir() {
            self.back();
            self.temporary = None;
            self.folders.add(p);
            self.folders_open = true;
            self.save();
            self.source = None;
            self.reload();
        } else {
            self.err = "Choose a supported photo, video or folder".into()
        }
        self.repaint()
    }
    fn reload(&mut self) {
        self.scan += 1;
        self.filter = 0;
        self.scroll = 0;
        self.search = false;
        self.query.clear();
        self.metadata.clear();
        self.menu = None;
        self.files.clear();
        self.by_path.clear();
        self.ratios.clear();
        self.layout = Default::default();
        self.list.clear();
        self.thumbs.clear();
        self.fifo.clear();
        self.bytes = 0;
        self.errors = 0;
        let roots = if let Some(p) = &self.temporary {
            vec![p.clone()]
        } else if let Some(i) = self.source {
            vec![self.folders.active[i].clone()]
        } else {
            self.folders.active.clone()
        };
        self.busy = true;
        self.pool.replace(true, self.scan, vec![]);
        self.pool.scan(
            self.scan,
            roots,
            self.temporary.is_none(),
            if self.temporary.is_some() {
                vec![]
            } else {
                self.folders.excluded.clone()
            },
        );
    }
    fn apply_filter(&mut self) {
        self.layout.span = 0;
        let query = self.query.to_lowercase();
        self.list = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                let selected = match self.filter {
                    0 => true,
                    3 => self.stars.contains(*p),
                    f => kind(p) == Some(f == 2),
                };
                selected
                    && (query.is_empty() || p.to_string_lossy().to_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
        match self.sort {
            1 => self
                .list
                .sort_by_key(|&i| std::cmp::Reverse(self.metadata[i].0)),
            2 => self.list.sort_by_key(|&i| self.metadata[i].0),
            3 => self
                .list
                .sort_by_cached_key(|&i| name(&self.files[i]).to_lowercase()),
            _ => {}
        }
        self.index = self
            .list
            .iter()
            .position(|&i| Some(&self.files[i]) == self.current.as_ref())
            .unwrap_or(0)
    }
    unsafe fn receive(&mut self) {
        let mut changed = false;
        while let Ok(e) = self.pool.rx.try_recv() {
            changed |= self.current.is_none() || !matches!(e, media::Event::Thumb(..));
            self.accept(e);
        }
        if changed {
            self.repaint()
        }
    }
    unsafe fn accept(&mut self, e: media::Event) {
        match e {
            media::Event::Scan(id, v, n) if id == self.scan => {
                (self.files, self.metadata) = v.into_iter().map(|(p, t, b)| (p, (t, b))).unzip();
                self.ratios = vec![4. / 3.; self.files.len()];
                self.by_path = self
                    .files
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (p.clone(), i))
                    .collect();
                self.errors = n;
                self.busy = false;
                self.apply_filter()
            }
            media::Event::Preview(id, p)
                if id == self.serial && self.pic.is_none() && self.err.is_empty() =>
            {
                self.preview = Some(p)
            }
            media::Event::Scaled(id, p) if id == self.serial && self.requested == (p.w, p.h) => {
                self.scaled = Some(p.into())
            }
            media::Event::Photo(id, r) if id == self.serial => {
                KillTimer(Some(self.hwnd), 3);
                self.started = Instant::now();
                match r {
                    Ok(p) => {
                        self.preview = None;
                        self.pic = Some(p.into());
                        SetTimer(Some(self.hwnd), 4, 350, None);
                    }
                    Err(_) => {
                        self.load_failed = true;
                        self.err = "Original unavailable".into()
                    }
                }
            }
            media::Event::Thumb(id, p, t) if id == self.scan && !self.thumbs.contains_key(&p) => {
                self.bytes += t.as_ref().map_or(0, |v| v.data.len());
                self.fifo.push_back(p.clone());
                if let (Some(img), Some(&i)) = (&t, self.by_path.get(&p)) {
                    let r = img.w as f32 / img.h as f32;
                    if self.ratios[i] != r {
                        self.ratios[i] = r;
                        if self.tiles {
                            self.layout.span = 0
                        }
                    }
                }
                self.thumbs.insert(p, t);
                while self.bytes > 72 * 1024 * 1024 || self.fifo.len() > 800 {
                    if let Some(Some(v)) = self.thumbs.remove(&self.fifo.pop_front().unwrap()) {
                        self.bytes -= v.data.len()
                    }
                }
            }
            _ => {}
        }
    }
    unsafe fn clear(&mut self) {
        self.hdr.clear();
        self.serial += 1;
        self.pic = None;
        self.preview = None;
        self.scaled = None;
        self.requested = (0, 0);
        self.spinner_x = 0;
        self.load_failed = false;
        self.err.clear();
        self.zoom = 0.;
        self.pan = (0, 0);
        self.drag = None;
        if let Some(player) = self.player.take() {
            ShowWindow(self.child, SW_HIDE);
            player.Shutdown();
        }
        self.pool.replace(false, self.serial, vec![]);
        KillTimer(Some(self.hwnd), 2);
        KillTimer(Some(self.hwnd), 3);
        KillTimer(Some(self.hwnd), 4);
    }
    unsafe fn open(&mut self, p: PathBuf) {
        self.clear();
        self.pool.replace(true, self.scan, vec![]);
        self.search = false;
        self.current = Some(p.clone());
        if kind(&p) == Some(true) {
            self.info = false;
        }
        self.started = Instant::now();
        if kind(&p) == Some(true) {
            self.layout_video();
            match video_player(&p, self.child) {
                Ok(player) => {
                    self.player = Some(player);
                    ShowWindow(self.child, SW_SHOWNA);
                    SetTimer(Some(self.hwnd), 2, 250, None);
                }
                Err(_) => {
                    self.load_failed = true;
                    self.err = "Video unavailable".into()
                }
            }
        } else {
            self.preview = self.thumbs.get(&p).and_then(|x| x.clone());
            self.pool.open(self.serial, Some(p), self.preview.is_some());
            SetTimer(Some(self.hwnd), 3, 60, None);
        }
        self.repaint()
    }
    unsafe fn layout_video(&self) {
        let mut r = RECT::default();
        GetClientRect(self.hwnd, &mut r);
        let pad = if self.full.is_some() {
            0
        } else {
            (TOP as f64 * self.scale).round() as i32
        };
        let bottom = if self.full.is_some() {
            0
        } else {
            (BOTTOM as f64 * self.scale).round() as i32
        };
        MoveWindow(
            self.child,
            0,
            pad,
            r.right,
            (r.bottom - pad - bottom).max(1),
            true,
        );
        if let Some(v) = &self.player {
            v.UpdateVideo();
        }
    }
    unsafe fn back(&mut self) {
        self.clear();
        self.current = None;
        self.info = false;
        if self.filter == 3 {
            self.apply_filter()
        }
        self.slide = false;
        KillTimer(Some(self.hwnd), 1);
        if self.full.is_some() {
            self.fullscreen()
        }
    }
    unsafe fn step(&mut self, d: isize) {
        let n = self.list.len();
        if n == 0 {
            return;
        }
        self.direction = if d < 0 { -1 } else { 1 };
        self.index = (self.index as isize + d).rem_euclid(n as isize) as usize;
        self.open(self.files[self.list[self.index]].clone())
    }
    unsafe fn fullscreen(&mut self) {
        let h = self.hwnd;
        let visible = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32) & WS_VISIBLE;
        if let Some(place) = self.full.take() {
            SetWindowLongW(
                h,
                GWL_STYLE,
                (WS_OVERLAPPEDWINDOW | visible | WS_CLIPCHILDREN).0 as _,
            );
            SetWindowPlacement(h, &place);
            SetWindowPos(
                h,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_NOZORDER,
            );
        } else {
            let mut place = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as _,
                ..Default::default()
            };
            GetWindowPlacement(h, &mut place);
            self.full = Some(place);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
            let r = mi.rcMonitor;
            SetWindowLongW(h, GWL_STYLE, (WS_POPUP | visible | WS_CLIPCHILDREN).0 as _);
            SetWindowPos(
                h,
                Some(HWND_TOP),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_FRAMECHANGED,
            );
        }
        if self.player.is_some() {
            self.layout_video()
        }
    }
    unsafe fn times(&self) -> (i64, i64) {
        let Some(v) = &self.player else { return (0, 0) };
        let get = |r: Result<PROPVARIANT>| r.and_then(|p| PropVariantToInt64(&p)).unwrap_or(0);
        (
            get(v.GetPosition(&MFP_POSITIONTYPE_100NS)),
            get(v.GetDuration(&MFP_POSITIONTYPE_100NS)),
        )
    }
    unsafe fn seek(&self, f: f64) {
        if let Some(v) = &self.player {
            let mut p = PROPVARIANT::default();
            let val = &mut *p.Anonymous.Anonymous;
            val.vt = VT_I8;
            val.Anonymous.hVal = (self.times().1 as f64 * f.clamp(0., 1.)) as i64;
            v.SetPosition(&MFP_POSITIONTYPE_100NS, &p);
        }
    }
    fn ratio(&self) -> f64 {
        if self.zoom > 0. {
            return self.zoom;
        }
        self.pic.as_ref().map_or(1., |p| {
            (self.view.2 as f64 / p.w as f64)
                .min(self.view.3 as f64 / p.h as f64)
                .min(1.)
                .max(0.001)
        })
    }
    fn reveal(&mut self, p: &Path) {
        use std::os::windows::process::CommandExt;
        let mut arg = std::ffi::OsString::from("/select,\"");
        arg.push(p);
        arg.push("\"");
        if std::process::Command::new("explorer.exe")
            .raw_arg(arg)
            .spawn()
            .is_err()
        {
            self.err = "Could not open Explorer".into()
        }
    }
    fn toggle_favorite(&mut self, p: &Path) {
        if !self.stars.remove(p) {
            self.stars.insert(p.to_owned());
        }
        let save = config().with_file_name("favorites.txt");
        let _ = std::fs::create_dir_all(save.parent().unwrap());
        if std::fs::write(
            save,
            self.stars
                .iter()
                .map(|v| v.to_string_lossy())
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .is_err()
        {
            self.err = "Unable to save favorites".into()
        }
        if self.current.is_none() && self.filter == 3 {
            self.apply_filter()
        }
    }
    unsafe fn act(&mut self, a: Act) {
        use Act::*;
        self.folder_tip = None;
        let menu = self.menu.take();
        match a {
            Sidebar => self.collapsed = !self.collapsed,
            FoldersToggle => self.folders_open = !self.folders_open,
            Hdr => {
                self.hdr.enabled = !self.hdr.enabled;
                self.hdr.clear()
            }
            Retry => {
                if let Some(p) = self.current.clone() {
                    self.open(p)
                }
            }
            Search => self.search = true,
            ClearSearch => {
                self.search = false;
                self.query.clear();
                self.scroll = 0;
                self.apply_filter()
            }
            Sort | View => {
                if menu != Some(a) {
                    self.menu = Some(a)
                }
            }
            Dismiss => {}
            Style(tiles) => {
                if self.tiles != tiles {
                    let anchor = self.layout.first(self.scroll);
                    self.tiles = tiles;
                    self.layout
                        .arrange(self.layout.span, tiles, &self.list, &self.ratios);
                    self.scroll = self.layout.cells.get(anchor).map_or(0, |b| b.1);
                }
            }
            Order(i) => {
                self.sort = i;
                self.scroll = 0;
                self.apply_filter()
            }
            Speed => {
                PostMessageW(Some(self.hwnd), WM_APP + 6, WPARAM(0), LPARAM(0));
            }
            Details => self.info = !self.info,
            Reveal => {
                if let Some(p) = self.current.clone() {
                    self.reveal(&p)
                }
            }
            Star => {
                if let Some(p) = self.current.clone() {
                    self.toggle_favorite(&p)
                }
            }
            Add | File => {
                PostMessageW(
                    Some(self.hwnd),
                    WM_APP + 2,
                    WPARAM((a == Add) as _),
                    LPARAM(0),
                );
            }
            All | Root(_) | Remove(_) | Refresh => {
                if a != Refresh {
                    self.temporary = None;
                    self.source = None;
                    if let Root(i) = a {
                        if i >= self.folders.active.len() {
                            return;
                        }
                        self.source = Some(i)
                    }
                    if let Remove(i) = a {
                        if i >= self.folders.active.len() {
                            return;
                        }
                        self.folders.remove(i);
                        self.save()
                    }
                }
                self.reload()
            }
            Filter(f) => {
                self.filter = f;
                self.scroll = 0;
                self.apply_filter()
            }
            Open(i) => {
                if i < self.list.len() {
                    self.index = i;
                    self.step(0)
                }
            }
            Back => self.back(),
            Next => self.step(1),
            Prev => self.step(-1),
            Full => self.fullscreen(),
            Slide => {
                if self.current.is_none() {
                    if self.list.is_empty() {
                        return;
                    }
                    self.index = 0;
                    self.step(0)
                }
                self.slide = !self.slide;
                if self.slide {
                    self.started = Instant::now();
                    SetTimer(Some(self.hwnd), 1, 300, None);
                } else {
                    KillTimer(Some(self.hwnd), 1);
                }
            }
            Fit | Actual => {
                self.zoom = if a == Fit { 0. } else { 1. };
                self.pan = (0, 0)
            }
            In | Out => {
                let r = self.ratio();
                self.zoom = (r * if a == In { 1.25 } else { 0.8 }).clamp(0.001, 16.);
                let k = self.zoom / r;
                self.pan = ((self.pan.0 as f64 * k) as _, (self.pan.1 as f64 * k) as _)
            }
            Play => {
                if let Some(v) = &self.player {
                    if v.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_PLAYING) {
                        v.Pause();
                    } else {
                        if v.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_STOPPED) {
                            self.seek(0.)
                        }
                        v.Play();
                    }
                }
            }
            Mute => {
                if let Some(v) = &self.player {
                    v.SetMute(!v.GetMute().unwrap_or_default().as_bool());
                }
            }
            Seek => {}
            Help => self.help = true,
            CloseHelp => self.help = false,
        }
        self.hover = None;
        self.repaint()
    }
}

thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if matches!(msg, WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR)
        && let Some(result) = menus::message(msg, w, l)
    {
        return result;
    }
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    if msg == WM_GETMINMAXINFO {
        let info = &mut *(l.0 as *mut MINMAXINFO);
        let s = GetDpiForWindow(h) as i32;
        info.ptMinTrackSize = POINT {
            x: 780 * s / 96,
            y: 550 * s / 96,
        };
        return LRESULT(0);
    }
    if msg == WM_CONTEXTMENU
        && l.0 != -1
        && menus::context(
            h,
            POINT {
                x: l.0 as i16 as i32,
                y: (l.0 >> 16) as i16 as i32,
            },
        )
    {
        return LRESULT(0);
    }
    if msg == WM_APP + 6 {
        menus::interval(h);
        return LRESULT(0);
    }
    if msg == WM_APP + 2 {
        if let Ok(p) = choose(h, w.0 == 1) {
            APP.with_borrow_mut(|a| a.as_mut().unwrap().load(p))
        }
        return LRESULT(0);
    }
    let handled = APP.with(|cell| {
        let Ok(mut holder) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(a) = holder.as_mut() else {
            return false;
        };
        let (px, py) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
        let (x, y) = ((px as f64 / a.scale) as i32, (py as f64 / a.scale) as i32);
        let viewer = a.current.is_some();
        use Act::*;
        match msg {
            WM_PAINT => a.paint(),
            WM_ERASEBKGND => return true,
            WM_SIZE => {
                if a.player.is_some() {
                    a.layout_video()
                }
                a.repaint()
            }
            WM_DPICHANGED => {
                a.scale = (w.0 as u16) as f64 / 96.;
                let r = *(l.0 as *const RECT);
                MoveWindow(h, r.left, r.top, r.right - r.left, r.bottom - r.top, true);
                if a.player.is_some() {
                    a.layout_video()
                }
                a.repaint()
            }
            WM_DROPFILES => {
                let d = HDROP(w.0 as _);
                let n = DragQueryFileW(d, 0, None);
                let mut data = vec![0; n as usize + 1];
                DragQueryFileW(d, 0, Some(&mut data));
                DragFinish(d);
                a.load(PathBuf::from(std::ffi::OsString::from_wide(
                    &data[..n as usize],
                )))
            }
            WM_TIMER if w.0 == 1 && a.slide => {
                let elapsed = a.started.elapsed().as_secs();
                let done = if let Some(v) = &a.player {
                    let (pos, total) = a.times();
                    elapsed >= 1
                        && (v.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_STOPPED)
                            || total > 0 && pos >= total - 1000000)
                } else {
                    elapsed >= a.interval && (a.pic.is_some() || !a.err.is_empty())
                };
                if done {
                    a.step(1)
                }
            }
            WM_TIMER if w.0 == 4 => {
                KillTimer(Some(h), 4);
                let pos = if viewer && a.pic.is_some() && a.list.len() > 1 {
                    Some(
                        (a.index as isize + a.direction).rem_euclid(a.list.len() as isize) as usize,
                    )
                } else if !viewer && let Some(Open(i)) = a.hover {
                    Some(i)
                } else {
                    None
                };
                if let Some(&i) = pos.and_then(|i| a.list.get(i)) {
                    a.pool.prepare(a.serial, &a.files[i]);
                }
            }
            WM_TIMER if w.0 == 3 => {
                a.receive();
                a.animate_loading()
            }
            WM_MOVE | WM_DISPLAYCHANGE => {
                a.hdr.refresh(msg == WM_DISPLAYCHANGE);
                return false;
            }
            _ if msg == WM_APP + 4 => a.hdr.receive(),
            WM_TIMER if w.0 == 2 => {
                if a.full.is_none() {
                    a.repaint()
                }
            }
            WM_TIMER if w.0 == 5 => {
                KillTimer(Some(h), 5);
                if let Some(Root(i)) = a.hover
                    && !viewer
                {
                    a.folder_tip = Some(i);
                    a.repaint()
                }
            }
            windows::Win32::UI::Controls::WM_MOUSELEAVE => {
                if !viewer {
                    KillTimer(Some(h), 4);
                }
                KillTimer(Some(h), 5);
                a.folder_tip = None;
                if a.hover.take().is_some() {
                    a.repaint()
                }
            }
            WM_MOUSEMOVE => {
                if let Some((u, v)) = a.drag {
                    a.pan.0 += px - u;
                    a.pan.1 += py - v;
                    a.drag = Some((px, py));
                    a.repaint()
                } else {
                    let hit = a.hits.iter().rev().find(|(b, _)| b.has(x, y)).map(|i| i.1);
                    if hit != a.hover {
                        a.folder_tip = None;
                        KillTimer(Some(h), 5);
                        if hit.is_some() {
                            TrackMouseEvent(&mut TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: h,
                                ..Default::default()
                            });
                        }
                        if matches!(hit, Some(Root(_))) {
                            SetTimer(Some(h), 5, 420, None);
                        }
                        if !viewer {
                            KillTimer(Some(h), 4);
                            if matches!(hit, Some(Open(_))) {
                                SetTimer(Some(h), 4, 320, None);
                            }
                        }
                        a.hover = hit;
                        a.repaint()
                    }
                    if hit.is_some() {
                        SetCursor(LoadCursorW(None, IDC_HAND).ok());
                    }
                }
            }
            WM_LBUTTONDOWN => {
                if let Some(&(b, act)) = a.hits.iter().rev().find(|(b, _)| b.has(x, y)) {
                    if act != Search {
                        a.search = false;
                    }
                    if act == Seek {
                        a.seek((x - b.0) as f64 / b.2 as f64)
                    }
                    a.act(act)
                } else if a.pic.is_some() {
                    a.drag = Some((px, py));
                    SetCapture(h);
                }
            }
            WM_CAPTURECHANGED => a.drag = None,
            WM_LBUTTONUP => {
                a.drag = None;
                ReleaseCapture();
            }
            WM_LBUTTONDBLCLK if viewer && a.view.has(px, py) => a.act(Full),
            WM_MOUSEWHEEL if !a.help => {
                a.menu = None;
                let d = (w.0 >> 16) as i16 as i32;
                if viewer {
                    if a.pic.is_some() {
                        let mut pt = POINT { x: px, y: py };
                        ScreenToClient(h, &mut pt);
                        let before = a.ratio();
                        a.act(if d > 0 { In } else { Out });
                        if a.view.has(pt.x, pt.y) {
                            let shift = 1. - a.ratio() / before;
                            a.pan.0 += ((pt.x - a.view.2 / 2) as f64 * shift).round() as i32;
                            a.pan.1 +=
                                ((pt.y - a.view.1 - a.view.3 / 2) as f64 * shift).round() as i32;
                        }
                    }
                } else {
                    let mut pt = POINT { x: px, y: py };
                    ScreenToClient(h, &mut pt);
                    if !a.collapsed && pt.x < (216. * a.scale) as i32 {
                        a.folder_tip = None;
                        a.hover = None;
                        KillTimer(Some(h), 5);
                        a.side_scroll -= d.signum()
                    } else {
                        a.scroll = (a.scroll - d).clamp(0, a.max)
                    }
                    a.repaint()
                }
            }
            WM_CHAR if !viewer && a.search && !a.help => {
                if let Some(ch) = char::from_u32(w.0 as u32).filter(|ch| !ch.is_control()) {
                    if a.query.len() < 256 {
                        a.query.push(ch);
                        a.scroll = 0;
                        a.apply_filter();
                        a.repaint()
                    }
                }
            }
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(w.0 as u16);
                let ctrl = GetKeyState(VK_CONTROL.0 as _) < 0;
                if a.menu.is_some() && key == VK_ESCAPE {
                    a.act(Dismiss)
                } else if a.help {
                    a.act(CloseHelp)
                } else if !viewer && ctrl && key == VK_B {
                    a.act(Sidebar)
                } else if !viewer && ctrl && key == VK_F {
                    a.act(Search)
                } else if !viewer && a.search && key == VK_BACK {
                    a.query.pop();
                    a.scroll = 0;
                    a.apply_filter();
                    a.repaint()
                } else if !viewer && key == VK_ESCAPE {
                    a.act(ClearSearch)
                } else if ctrl && key == VK_O {
                    a.act(File)
                } else if ctrl && key == VK_L {
                    a.act(Add)
                } else if key == VK_ESCAPE {
                    if a.info {
                        a.act(Details)
                    } else if a.full.is_some() {
                        a.act(Full)
                    } else if viewer {
                        a.act(Back)
                    }
                } else if key == VK_F5 {
                    a.act(Slide)
                } else if viewer {
                    match key {
                        VK_H => a.act(Hdr),
                        VK_R => a.act(Retry),
                        VK_F11 | VK_RETURN => a.act(Full),
                        VK_RIGHT | VK_LEFT if ctrl && a.player.is_some() => {
                            let (pos, duration) = a.times();
                            if duration > 0 {
                                a.seek(
                                    (pos + if key == VK_RIGHT {
                                        50_000_000
                                    } else {
                                        -50_000_000
                                    }) as f64
                                        / duration as f64,
                                )
                            }
                        }
                        VK_UP | VK_DOWN if a.player.is_some() => {
                            if let Some(v) = &a.player {
                                let volume = v.GetVolume().unwrap_or(1.);
                                v.SetVolume(
                                    (volume + if key == VK_UP { 0.05 } else { -0.05 })
                                        .clamp(0., 1.),
                                );
                            }
                        }
                        VK_RIGHT | VK_NEXT => a.act(Next),
                        VK_LEFT | VK_PRIOR => a.act(Prev),
                        VK_HOME => {
                            a.index = 0;
                            a.step(0)
                        }
                        VK_END => {
                            a.index = a.list.len().saturating_sub(1);
                            a.step(0)
                        }
                        VK_SPACE => a.act(if a.player.is_some() { Play } else { Slide }),
                        VK_M => a.act(Mute),
                        VK_F => a.act(Star),
                        VK_I if a.player.is_none() => a.act(Details),
                        VK_E => a.act(Reveal),
                        VK_0 => a.act(Fit),
                        VK_1 => a.act(Actual),
                        VK_ADD | VK_OEM_PLUS => a.act(In),
                        VK_SUBTRACT | VK_OEM_MINUS => a.act(Out),
                        VK_BACK => a.act(Back),
                        _ => return false,
                    }
                } else {
                    match key {
                        VK_F1 => a.act(Help),
                        VK_RETURN => a.act(Open(0)),
                        VK_HOME => a.scroll = 0,
                        VK_END => a.scroll = a.max,
                        VK_DOWN | VK_NEXT => a.scroll += 220,
                        VK_UP | VK_PRIOR => a.scroll -= 220,
                        _ => return false,
                    }
                    a.repaint()
                }
            }
            _ if msg == WM_APP + 1 => a.receive(),
            _ => return false,
        }
        true
    });
    if handled {
        LRESULT(0)
    } else {
        DefWindowProcW(h, msg, w, l)
    }
}
unsafe fn frames_icon(size: i32) -> HICON {
    let instance = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
    let handle = LoadImageW(
        Some(instance),
        PCWSTR(1usize as *const u16),
        IMAGE_ICON,
        size,
        size,
        LR_SHARED,
    )
    .unwrap_or_default();
    HICON(handle.0)
}
fn main() -> Result<()> {
    unsafe {
        let mut args = std::env::args_os().skip(1);
        if let Some(mode) = args
            .next()
            .filter(|v| v == "--frames-wic" || v == "--frames-jpeg")
        {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let ok = args
                .next()
                .is_some_and(|p| loader::worker(&mode, Path::new(&p)));
            std::process::exit(if ok { 0 } else { 1 });
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("Frames.Window");
        let wc = WNDCLASSW {
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hIcon: frames_icon(GetSystemMetrics(SM_CXICON)),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let s = GetDpiForSystem() as i32;
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Frames"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            (1180 * s / 96).min(GetSystemMetrics(SM_CXSCREEN)),
            (800 * s / 96).min(GetSystemMetrics(SM_CYSCREEN) - 60),
            None,
            None,
            Some(instance),
            None,
        )?;
        DwmSetWindowAttribute(
            h,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&1i32 as *const i32).cast(),
            4,
        );
        let caption = ui::caption();
        DwmSetWindowAttribute(
            h,
            DWMWA_CAPTION_COLOR,
            (&caption as *const COLORREF).cast(),
            4,
        );
        DwmSetWindowAttribute(
            h,
            DWMWA_BORDER_COLOR,
            (&caption as *const COLORREF).cast(),
            4,
        );
        SendMessageW(
            h,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(
                frames_icon(GetSystemMetrics(SM_CXSMICON)).0 as isize,
            )),
        );
        DragAcceptFiles(h, true);
        let mut a = App::new(h)?;
        if let Some(arg) = std::env::args_os().nth(1) {
            a.load(std::path::absolute(&arg).unwrap_or_else(|_| arg.into()))
        } else {
            a.reload()
        }
        APP.with_borrow_mut(|v| *v = Some(a));
        ShowWindow(h, SW_SHOW);
        PostMessageW(Some(h), WM_MOVE, WPARAM(0), LPARAM(0));
        UpdateWindow(h);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with_borrow_mut(|v| {
            if let Some(mut a) = v.take() {
                a.clear()
            }
        });
        CoUninitialize();
        Ok(())
    }
}

#[test]
#[ignore = "local Pictures library and FRAMES_TEST_IMAGE integration benchmark"]
fn responsiveness() {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
        let class = w!("Frames.Test");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        });
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Frames test"),
            WS_POPUP,
            0,
            0,
            2560,
            1511,
            None,
            None,
            Some(instance),
            None,
        )
        .unwrap();
        let mut a = App::new(h).unwrap();
        a.scale = 1.25;
        // Slow opens and fallback attempts must never put a button over the subject.
        a.current = Some(PathBuf::from("slow.jpg"));
        a.started = Instant::now() - std::time::Duration::from_secs(4);
        for preview in [
            None,
            Some(Pixels {
                w: 1,
                h: 1,
                data: vec![0; 4],
            }),
        ] {
            a.preview = preview;
            a.paint();
            assert!(!a.hits.iter().any(|(_, act)| *act == Act::Retry));
        }
        a.accept(media::Event::Photo(a.serial, Err(E_FAIL.into())));
        a.paint();
        let retry = a.hits.iter().find(|(_, act)| *act == Act::Retry).unwrap().0;
        assert!(retry.0 + retry.2 < 500 && retry.1 + retry.3 < 150);
        a.back();
        let path = PathBuf::from(std::env::var_os("FRAMES_TEST_IMAGE").unwrap());
        let pump = |a: &mut App| {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(h), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_APP + 1 {
                    a.receive();
                    a.paint()
                } else {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        a.folders = Folders::read(pictures(), "");
        let t = Instant::now();
        a.reload();
        while a.busy && t.elapsed().as_secs() < 30 {
            pump(&mut a)
        }
        println!(
            "Pictures: {} media in {:?}, {} inaccessible folders, contains test file: {}",
            a.files.len(),
            t.elapsed(),
            a.errors,
            a.files.contains(&path)
        );
        assert!(!a.busy && !a.files.is_empty());
        assert!(
            a.list
                .windows(2)
                .all(|i| a.metadata[i[0]].0 >= a.metadata[i[1]].0)
        );
        assert!(!a.tiles);
        assert_eq!(a.interval, 3);
        // Exercise compact controls at a 760 logical pixel client width.
        a.scale = 2560. / 760.;
        a.paint();
        let mut right = 216;
        for action in [
            Act::Filter(0),
            Act::Filter(1),
            Act::Filter(2),
            Act::Filter(3),
            Act::Slide,
            Act::Sort,
            Act::View,
            Act::Refresh,
            Act::Search,
        ] {
            let (b, _) = a.hits.iter().find(|(_, act)| *act == action).unwrap();
            assert!(b.0 >= right && b.1 == 15 && b.0 + b.2 <= 760);
            right = b.0 + b.2;
        }
        a.act(Act::FoldersToggle);
        a.paint();
        assert!(!a.hits.iter().any(|(_, act)| matches!(act, Act::Root(_))));
        a.act(Act::FoldersToggle);
        a.scale = 1.25;
        a.paint();
        let hit = |action| a.hits.iter().find(|(_, act)| *act == action).unwrap().0;
        let help = hit(Act::Help);
        let toggle = hit(Act::Sidebar);
        assert_eq!(help.1, toggle.1);
        assert!(help.0 + help.2 <= toggle.0);
        let photos = hit(Act::Filter(1));
        assert!(photos.2 > 69 && hit(Act::Filter(2)).0 - photos.0 - photos.2 > 2);
        a.hover = Some(Act::Root(0));
        a.folder_tip = Some(0);
        a.paint();
        let span = a.layout.span;
        a.act(Act::Sidebar);
        a.paint();
        assert!(a.layout.span > span);
        a.act(Act::Sidebar);
        a.paint();
        a.act(Act::View);
        a.paint();
        assert!(a.hits.iter().any(|(_, act)| *act == Act::Style(true)));
        a.act(Act::Style(true));
        a.paint();
        assert!(a.layout.tiles);
        a.act(Act::Style(false));
        a.paint();
        let original_count = a.files.len();
        if a.files.contains(&path) {
            a.folders.add(path.parent().unwrap().to_owned());
            a.reload();
            let t = Instant::now();
            while a.busy && t.elapsed().as_secs() < 20 {
                pump(&mut a)
            }
            assert_eq!(
                original_count,
                a.files.len(),
                "nested custom folder duplicated library items"
            );
            assert_eq!(a.files.iter().filter(|p| *p == &path).count(), 1);
        }
        for _ in 0..3 {
            let start = Instant::now();
            a.load(path.clone());
            a.paint();
            let mut preview = None;
            let mut decoded = None;
            let mut worst = std::time::Duration::ZERO;
            while a.scaled.is_none() && start.elapsed().as_secs() < 10 {
                let t = Instant::now();
                pump(&mut a);
                worst = worst.max(t.elapsed());
                if a.preview.is_some() && preview.is_none() {
                    preview = Some(start.elapsed())
                }
                if a.pic.is_some() && decoded.is_none() {
                    decoded = Some(start.elapsed())
                }
            }
            assert!(a.scaled.is_some(), "{}", a.err);
            let ready = start.elapsed();
            let late = Pixels {
                w: 1,
                h: 1,
                data: vec![0; 4],
            };
            a.accept(media::Event::Preview(a.serial, late.clone()));
            a.accept(media::Event::Photo(a.serial - 1, Ok(late)));
            assert!(a.preview.is_none() && a.pic.as_ref().unwrap().w > 1);
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("jpg"))
            {
                assert!(a.preview.is_none());
                let orig = a.pic.as_ref().unwrap();
                let fit = a.scaled.as_ref().unwrap();
                println!("source {}x{} fit {}x{}", orig.w, orig.h, fit.w, fit.h);
                if orig.w == 4000 && orig.h == 3000 {
                    assert_eq!(fit.h, a.view.3);
                    assert_eq!(fit.w, (a.view.3 as f64 * 4. / 3.).round() as i32);
                }
            }
            let t = Instant::now();
            for _ in 0..30 {
                a.repaint();
                a.paint();
            }
            GdiFlush();
            println!(
                "preview {preview:?} full {decoded:?} fitted {ready:?} max message batch {worst:?} cached redraw {:?}",
                t.elapsed() / 30
            );
        }
        a.back();
        a.pool.prepare(a.serial, &path);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let t = Instant::now();
        a.open(path.clone());
        while a.pic.is_none() && t.elapsed().as_secs() < 5 {
            pump(&mut a)
        }
        assert!(a.pic.is_some());
        let original = t.elapsed();
        while a.scaled.is_none() && t.elapsed().as_secs() < 5 {
            pump(&mut a)
        }
        println!("Prepared open: full {original:?}, fitted {:?}", t.elapsed());
        a.thumbs.insert(
            path.clone(),
            Some(Pixels {
                w: 1,
                h: 1,
                data: vec![0; 4],
            }),
        );
        a.open(path.clone());
        assert_eq!(a.preview.as_ref().unwrap().w, 1);
        a.thumbs.clear();
        // Force a navigation burst while a large decode is in flight.
        a.open(path.clone());
        std::thread::sleep(std::time::Duration::from_millis(75));
        let t = Instant::now();
        for _ in 0..8 {
            a.open(path.clone());
            a.paint()
        }
        let last = Instant::now();
        let mut preview = None;
        while a.scaled.is_none() && last.elapsed().as_secs() < 10 {
            pump(&mut a);
            if preview.is_none() && a.preview.is_some() {
                preview = Some(last.elapsed())
            }
        }
        println!(
            "8 repeated opens {:?}, latest preview {:?}, settled {:?}",
            last - t,
            preview,
            last.elapsed()
        );
        assert!(a.scaled.is_some());
        let pic = a.pic.as_ref().unwrap();
        let fit = a.scaled.as_ref().unwrap();
        let reference = pic.scaled(fit.w, fit.h).unwrap();
        assert!(
            fit.data == reference.data,
            "fit must be made from original pixels"
        );
        a.act(Act::Details);
        a.paint();
        assert!(a.info);
        a.act(Act::Details);
        a.act(Act::Full);
        assert!(a.full.is_some());
        a.paint();
        a.act(Act::Full);
        assert!(a.full.is_none());
        a.back();
        a.query = name(&path).to_lowercase();
        a.apply_filter();
        assert_eq!(a.list.len(), 1);
        a.stars.insert(path.clone());
        a.act(Act::Filter(3));
        assert_eq!(a.list.len(), 1);
        a.act(Act::Order(3));
        a.paint();
        if let Some(video) = std::env::var_os("FRAMES_VIDEO") {
            a.load(PathBuf::from(video));
            assert!(a.player.is_some(), "playback creation: {}", a.err);
            let wait = |a: &mut App, ms: u128| {
                let t = Instant::now();
                while t.elapsed().as_millis() < ms {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                    a.receive();
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            };
            wait(&mut a, 1300);
            println!(
                "video state {:?}, clock {:?}",
                a.player.as_ref().unwrap().GetState(),
                a.times()
            );
            assert!(a.times().0 > 0 && a.times().1 > 0);
            a.act(Act::Play);
            wait(&mut a, 300);
            assert_eq!(
                a.player.as_ref().unwrap().GetState().unwrap(),
                MFP_MEDIAPLAYER_STATE_PAUSED
            );
            a.seek(0.5);
            wait(&mut a, 500);
            assert!((a.times().0 as f64 / a.times().1 as f64 - 0.5).abs() < 0.05);
            a.act(Act::Play);
            wait(&mut a, 300);
            assert_eq!(
                a.player.as_ref().unwrap().GetState().unwrap(),
                MFP_MEDIAPLAYER_STATE_PLAYING
            );
            a.act(Act::Full);
            assert!(a.full.is_some());
            a.act(Act::Full);
        }
        a.clear();
        DestroyWindow(h).unwrap();
        CoUninitialize()
    }
}

#[test]
fn defaults_and_custom_folders_survive_restart() {
    let defaults = vec![
        PathBuf::from(r"C:\Pictures"),
        PathBuf::from(r"C:\Pictures\Cloud"),
    ];
    let mut f = Folders::read(defaults.clone(), r"D:\Existing");
    assert_eq!(f.active.len(), 3);
    f.add(PathBuf::from(r"c:\PICTURES"));
    f.add(PathBuf::from(r"D:\More"));
    assert_eq!(f.active.len(), 4);
    f.remove(1);
    let mut f = Folders::read(defaults.clone(), &f.serialize());
    assert_eq!(f.active.len(), 3);
    assert_eq!(f.excluded, vec![defaults[1].clone()]);
    f.remove(0);
    f.remove(0);
    f.remove(0);
    let mut f = Folders::read(defaults.clone(), &f.serialize());
    assert!(f.active.is_empty());
    f.add(defaults[1].clone());
    assert_eq!(
        Folders::read(defaults.clone(), &f.serialize()).active,
        vec![defaults[1].clone()]
    );
}
