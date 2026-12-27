use super::*;
use Act::*;
const BG: u32 = 0x111216;
const SIDE: u32 = 0x17181e;
pub fn caption() -> COLORREF {
    rgb(BG)
}
const CARD: u32 = 0x24252e;
const WHITE: u32 = 0xf5f5fa;
const MUTED: u32 = 0xaaaab9;
const LILAC: u32 = 0xbca9ff;
fn rgb(c: u32) -> COLORREF {
    COLORREF(c.swap_bytes() >> 8)
}
struct Canvas {
    dc: HDC,
    s: f64,
    hits: Vec<(Box2, Act)>,
    hover: Option<Act>,
    fonts: HashMap<(i32, bool), HFONT>,
}
impl Canvas {
    fn px(&self, n: i32) -> i32 {
        (n as f64 * self.s).round() as _
    }
    fn rect(&self, Box2(x, y, w, h): Box2) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    unsafe fn fill(&self, b: Box2, c: u32, r: i32) {
        let z = self.rect(b);
        let brush = CreateSolidBrush(rgb(c));
        if r == 0 {
            FillRect(self.dc, &z, brush);
        } else {
            let old = SelectObject(self.dc, brush.into());
            let pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
            RoundRect(
                self.dc,
                z.left,
                z.top,
                z.right + 1,
                z.bottom + 1,
                self.px(2 * r),
                self.px(2 * r),
            );
            SelectObject(self.dc, old);
            SelectObject(self.dc, pen);
        }
        DeleteObject(brush.into());
    }
    unsafe fn text(&mut self, b: Box2, t: &str, size: i32, c: u32, center: bool) {
        let icon = t.starts_with('\u{e000}')
            || t.chars()
                .next()
                .is_some_and(|v| ('\u{e001}'..='\u{f8ff}').contains(&v));
        let h = self.px(size.abs());
        let font = *self.fonts.entry((size, icon)).or_insert_with(|| {
            CreateFontW(
                -h,
                0,
                0,
                0,
                if size < 0 { 600 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                if icon {
                    w!("Segoe MDL2 Assets")
                } else {
                    w!("Segoe UI")
                },
            )
        });
        let old = SelectObject(self.dc, font.into());
        SetTextColor(self.dc, rgb(c));
        DrawTextW(
            self.dc,
            &mut t.encode_utf16().collect::<Vec<_>>(),
            &mut self.rect(b),
            DT_SINGLELINE
                | DT_VCENTER
                | DT_END_ELLIPSIS
                | DT_NOPREFIX
                | if center { DT_CENTER } else { DT_LEFT },
        );
        SelectObject(self.dc, old);
    }
    unsafe fn btn(&mut self, b: Box2, a: Act, t: &str, style: i32) {
        let hot = self.hover == Some(a);
        let color = match style {
            2 => {
                if hot {
                    0xd4c7ff
                } else {
                    LILAC
                }
            }
            1 => 0x39324f,
            _ if hot => 0x33343e,
            3 => CARD,
            _ => 0,
        };
        if color != 0 {
            self.fill(b, color, 8)
        }
        self.text(
            b,
            t,
            if t.chars().count() == 1 { 17 } else { -14 },
            match style {
                2 => BG,
                1 => LILAC,
                _ => WHITE,
            },
            true,
        );
        self.hits.push((b, a))
    }
    unsafe fn tint(&self, b: Box2) {
        let rect = self.rect(b);
        let sample = CreateCompatibleDC(Some(self.dc));
        let bitmap = CreateCompatibleBitmap(self.dc, 1, 1);
        let old = SelectObject(sample, bitmap.into());
        SetPixelV(sample, 0, 0, rgb(0x1a1b22));
        AlphaBlend(
            self.dc,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            sample,
            0,
            0,
            1,
            1,
            BLENDFUNCTION {
                SourceConstantAlpha: 194,
                ..Default::default()
            },
        );
        SelectObject(sample, old);
        DeleteObject(bitmap.into());
        DeleteDC(sample);
    }
    unsafe fn image(&self, p: &Pixels, b: Box2) {
        let Box2(x, y, w, h) = b;
        StretchDIBits(
            self.dc,
            x,
            y,
            w,
            h,
            0,
            0,
            p.w,
            p.h,
            Some(p.data.as_ptr().cast()),
            &p.info(),
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    unsafe fn card(&self, p: &Pixels, b: Box2) {
        let z = self.rect(b);
        let (w, h) = (z.right - z.left, z.bottom - z.top);
        let k = (w as f64 / p.w as f64).max(h as f64 / p.h as f64);
        let (a, d) = (
            (p.w as f64 * k).ceil() as i32,
            (p.h as f64 * k).ceil() as i32,
        );
        let region = CreateRoundRectRgn(
            z.left,
            z.top,
            z.right + 1,
            z.bottom + 1,
            self.px(16),
            self.px(16),
        );
        let save = SaveDC(self.dc);
        ExtSelectClipRgn(self.dc, Some(region), RGN_AND);
        self.image(p, Box2(z.left + (w - a) / 2, z.top + (h - d) / 2, a, d));
        RestoreDC(self.dc, save);
        DeleteObject(region.into());
    }
    unsafe fn nav(&mut self, y: i32, icon: &str, label: &str, a: Act, active: bool) {
        let b = Box2(14, y, 188, 42);
        if active || self.hover == Some(a) {
            self.fill(b, if active { 0x352f48 } else { CARD }, 8)
        }
        let c = if active { LILAC } else { WHITE };
        self.text(Box2(22, y, 34, 42), icon, 17, c, true);
        self.text(
            Box2(62, y, if matches!(a, Root(_)) { 105 } else { 134 }, 42),
            label,
            -14,
            c,
            false,
        );
        self.hits.push((b, a))
    }
}
impl App {
    unsafe fn draw_ring(&self, dc: HDC) {
        let px = |v: f64| (v * self.scale).round() as i32;
        let (x, y, r) = (self.spinner_x, px(15.), px(6.));
        let brush = CreateSolidBrush(rgb(BG));
        FillRect(
            dc,
            &RECT {
                left: x - r - 3,
                top: y - r - 3,
                right: x + r + 4,
                bottom: y + r + 4,
            },
            brush,
        );
        DeleteObject(brush.into());
        let theta = -(self.started.elapsed().as_secs_f32() * 310.) % 360.;
        for (angle, length, color) in [(0f32, 360., 0x393944), (theta, 112., LILAC)] {
            let pen = CreatePen(PS_SOLID, px(1.5).max(1), rgb(color));
            let old = SelectObject(dc, pen.into());
            let rad = angle.to_radians();
            MoveToEx(
                dc,
                x + (r as f32 * rad.cos()).round() as i32,
                y - (r as f32 * rad.sin()).round() as i32,
                None,
            );
            AngleArc(dc, x, y, r as _, angle, length);
            SelectObject(dc, old);
            DeleteObject(pen.into());
        }
    }
    pub unsafe fn animate_loading(&self) {
        if self.spinner_x > 0
            && self.pic.is_none()
            && !self.load_failed
            && self.full.is_none()
            && self.player.is_none()
            && self.current.is_some()
        {
            let dc = GetDC(Some(self.hwnd));
            self.draw_ring(dc);
            ReleaseDC(Some(self.hwnd), dc);
        }
    }
    pub unsafe fn paint(&mut self) {
        let mut ps = PAINTSTRUCT::default();
        let dst = BeginPaint(self.hwnd, &mut ps);
        let mut r = RECT::default();
        GetClientRect(self.hwnd, &mut r);
        let dc = CreateCompatibleDC(Some(dst));
        let bm = CreateCompatibleBitmap(dst, r.right, r.bottom);
        let old = SelectObject(dc, bm.into());
        SetBkMode(dc, TRANSPARENT);
        SetStretchBltMode(dc, HALFTONE);
        SetBrushOrgEx(dc, 0, 0, None);
        let mut c = Canvas {
            dc,
            s: self.scale,
            hits: vec![],
            hover: self.hover,
            fonts: HashMap::new(),
        };
        let (w, h) = (r.right, r.bottom);
        let (w, h) = if self.scale == 1. {
            (w, h)
        } else {
            (
                (r.right as f64 / self.scale).round() as i32,
                (r.bottom as f64 / self.scale).round() as i32,
            )
        };
        c.fill(
            Box2(0, 0, w + 2, h + 2),
            if self.current.is_some() { 0x090a0d } else { BG },
            0,
        );
        if self.current.is_some() {
            self.viewer(&mut c, w, h)
        } else {
            self.gallery(&mut c, w, h)
        }
        self.hits = c.hits;
        BitBlt(dst, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
        for f in c.fonts.values() {
            DeleteObject((*f).into());
        }
        SelectObject(dc, old);
        DeleteObject(bm.into());
        DeleteDC(dc);
        EndPaint(self.hwnd, &ps);
    }
    unsafe fn gallery(&mut self, c: &mut Canvas, w: i32, h: i32) {
        c.fill(Box2(0, 0, 216, h + 1), SIDE, 0);
        let side = c.px(36);
        DrawIconEx(
            c.dc,
            c.px(19),
            c.px(21),
            frames_icon(side),
            side,
            side,
            0,
            None,
            DI_NORMAL,
        );
        c.text(Box2(65, 17, 140, 44), "Frames", -24, WHITE, false);
        c.nav(
            87,
            "\u{e80a}",
            "Library",
            All,
            self.source.is_none() && self.temporary.is_none(),
        );
        c.nav(135, "\u{e8e5}", "Open file", File, false);
        c.text(Box2(26, 199, 134, 32), "FOLDERS", -12, MUTED, false);
        c.btn(Box2(165, 197, 34, 34), Add, "\u{e710}", 0);
        let n = ((h - 326) / 44).max(1);
        self.side_scroll = self
            .side_scroll
            .clamp(0, (self.folders.active.len() as i32 - n).max(0));
        for (j, p) in self
            .folders
            .active
            .iter()
            .enumerate()
            .skip(self.side_scroll as _)
            .take(n as _)
        {
            let y = 242 + (j as i32 - self.side_scroll) * 44;
            c.nav(y, "\u{e8b7}", &name(p), Root(j), self.source == Some(j));
            c.btn(Box2(168, y + 6, 30, 30), Remove(j), "\u{e711}", 0);
        }
        if self.folders.active.is_empty() {
            c.nav(242, "\u{e8b7}", "Add folder", Add, false)
        }
        c.nav(h - 62, "\u{e765}", "Shortcuts", Help, self.help);
        let x = 248;
        let span = w - x - 32;
        let title = self
            .temporary
            .as_ref()
            .or_else(|| self.source.and_then(|i| self.folders.active.get(i)))
            .map_or("Library".into(), |p| name(p));
        c.text(Box2(x, 20, span - 270, 46), &title, -30, WHITE, false);
        let status = if !self.err.is_empty() {
            self.err.clone()
        } else if self.busy {
            "Looking for photos and videos…".into()
        } else if self.errors > 0 {
            format!(
                "{} items   ·   {} folders unavailable",
                self.list.len(),
                self.errors
            )
        } else {
            format!("{} items", self.list.len())
        };
        c.text(Box2(x, 65, span, 22), &status, 14, MUTED, false);
        c.btn(Box2(w - 296, 32, 38, 38), Refresh, "\u{e72c}", 0);
        if !self.list.is_empty() {
            c.btn(Box2(w - 248, 32, 98, 38), Slide, "Slideshow", 3)
        }
        c.btn(Box2(w - 140, 32, 108, 38), Add, "Add folder", 2);
        for (i, label) in ["All", "Photos", "Videos"].iter().enumerate() {
            let b = [(0, 52), (60, 78), (146, 78)][i];
            c.btn(
                Box2(x + b.0, 104, b.1, 33),
                Filter(i as u8),
                label,
                if self.filter == i as u8 { 1 } else { 0 },
            )
        }
        c.btn(
            Box2(x + 232, 104, 38, 33),
            Filter(3),
            if self.filter == 3 {
                "\u{eb52}"
            } else {
                "\u{eb51}"
            },
            if self.filter == 3 { 1 } else { 0 },
        );
        let sw = (span - 370).clamp(80, 294);
        let sx = w - 122 - sw;
        let search_box = Box2(sx, 104, sw, 33);
        c.fill(search_box, if self.search { 0x39324f } else { CARD }, 8);
        c.hits.push((search_box, Search));
        c.text(Box2(sx + 4, 104, 26, 33), "\u{e721}", 14, LILAC, true);
        let input = if self.query.is_empty() && !self.search {
            if sw >= 155 {
                "Search   Ctrl+F".into()
            } else {
                "Search".into()
            }
        } else {
            format!("{}{}", self.query, if self.search { "|" } else { "" })
        };
        let clear = self.search || !self.query.is_empty();
        c.text(
            Box2(sx + 31, 104, sw - if clear { 60 } else { 35 }, 33),
            &input,
            14,
            if clear { WHITE } else { MUTED },
            false,
        );
        if clear {
            c.btn(Box2(sx + sw - 28, 106, 27, 29), ClearSearch, "\u{e711}", 0)
        }
        let sort_box = Box2(w - 114, 104, 37, 33);
        let view_box = Box2(w - 69, 104, 37, 33);
        c.btn(
            sort_box,
            Sort,
            "\u{e8cb}",
            if self.menu == Some(Sort) { 1 } else { 3 },
        );
        let view_hot = self.hover == Some(View) || self.menu == Some(View);
        c.fill(view_box, if view_hot { 0x39324f } else { CARD }, 8);
        let ink = if view_hot { LILAC } else { WHITE };
        for (row, split) in (if self.tiles { [6, 10] } else { [8, 8] })
            .into_iter()
            .enumerate()
        {
            let y = 112 + row as i32 * 10;
            c.fill(Box2(w - 60, y, split, 8), ink, 2);
            c.fill(Box2(w - 60 + split + 2, y, 16 - split, 8), ink, 2);
        }
        c.hits.push((view_box, View));
        if self.list.is_empty() {
            let m = x + span / 2;
            let y = (h + 146) / 2;
            c.fill(Box2(m - 48, y - 119, 82, 66), 0x494162, 12);
            c.fill(Box2(m - 34, y - 106, 82, 66), LILAC, 12);
            c.text(
                Box2(m - 34, y - 106, 82, 66),
                "\u{eb9f}",
                39,
                0x332354,
                true,
            );
            let empty = self.folders.active.is_empty() && self.temporary.is_none();
            c.text(
                Box2(x, y - 20, span, 40),
                if self.busy {
                    "Reading folders…"
                } else if empty {
                    "Your library starts here"
                } else {
                    "No matching media"
                },
                -25,
                WHITE,
                true,
            );
            c.text(
                Box2(x, y + 24, span, 26),
                if self.filter == 3 {
                    "Press F while viewing a photo or video to save it here."
                } else if !self.query.is_empty() {
                    "Try a different name or press Esc to clear your search."
                } else {
                    "Drop a photo, video or folder here to get started."
                },
                15,
                MUTED,
                true,
            );
            c.btn(Box2(m - 122, y + 72, 114, 40), File, "Open file", 3);
            c.btn(Box2(m + 4, y + 72, 118, 40), Add, "Add folder", 2);
            c.text(
                Box2(x, y + 135, span, 24),
                "Local folders and synced drives work offline with downloaded files.",
                13,
                MUTED,
                true,
            );
        } else {
            // Keep the top photo in place as new thumbnail dimensions arrive.
            let anchor = self.layout.first(self.scroll);
            let old = self.layout.cells.get(anchor).map(|b| b.1);
            self.layout
                .arrange(span, self.tiles, &self.list, &self.ratios);
            if self.tiles && self.scroll > 0 {
                if let (Some(top), Some(new)) = (old, self.layout.cells.get(anchor)) {
                    self.scroll += new.1 - top;
                }
            }
            self.max = (self.layout.height - (h - 164)).max(0);
            self.scroll = self.scroll.clamp(0, self.max);
            let save = SaveDC(c.dc);
            IntersectClipRect(c.dc, c.px(216), c.px(152), c.px(w), c.px(h));
            let mut jobs = vec![];
            for i in self.layout.first(self.scroll)..self.list.len() {
                let Box2(offset, top, tw, th) = self.layout.cells[i];
                let y = 159 + top - self.scroll;
                if y > h {
                    break;
                }
                let left = x + offset;
                let b = Box2(left, y, tw, th);
                let p = &self.files[self.list[i]];
                let hot = c.hover == Some(Open(i));
                if hot {
                    c.fill(Box2(left - 3, y - 3, tw + 6, th + 6), LILAC, 11)
                }
                if let Some(Some(img)) = self.thumbs.get(p) {
                    if self.tiles && (0.28..=4.).contains(&(img.w as f32 / img.h as f32)) {
                        let r = c.rect(b);
                        c.image(img, Box2(r.left, r.top, r.right - r.left, r.bottom - r.top))
                    } else {
                        c.card(img, b)
                    }
                } else {
                    c.fill(b, CARD, if self.tiles { 0 } else { 8 });
                    if !self.thumbs.contains_key(p) {
                        jobs.push(p.clone())
                    } else {
                        c.text(b, "\u{eb9f}", 28, MUTED, true)
                    }
                }
                if self.stars.contains(p) {
                    c.fill(Box2(left + tw - 38, y + 8, 30, 28), BG, 8);
                    c.text(
                        Box2(left + tw - 38, y + 8, 30, 28),
                        "\u{eb52}",
                        15,
                        LILAC,
                        true,
                    );
                }
                if kind(p) == Some(true) {
                    c.fill(
                        Box2(
                            left + 10,
                            if self.tiles { y + 8 } else { y + th - 38 },
                            30,
                            28,
                        ),
                        BG,
                        7,
                    );
                    c.text(
                        Box2(
                            left + 10,
                            if self.tiles { y + 8 } else { y + th - 38 },
                            30,
                            28,
                        ),
                        "\u{e768}",
                        13,
                        WHITE,
                        true,
                    )
                }
                if self.tiles {
                    if hot {
                        let width = (tw - 12).min(240);
                        c.fill(Box2(left + 6, y + th - 32, width, 26), BG, 5);
                        c.text(
                            Box2(left + 13, y + th - 32, width - 14, 26),
                            &name(p),
                            13,
                            WHITE,
                            false,
                        );
                    }
                } else {
                    c.text(
                        Box2(left + 2, y + th + 3, tw - 4, 28),
                        &name(p),
                        13,
                        if hot { WHITE } else { MUTED },
                        false,
                    );
                }
                let caption = if self.tiles { 0 } else { 30 };
                c.hits.push((
                    Box2(
                        left,
                        y.max(152),
                        tw,
                        (th + caption - (152 - y).max(0)).max(0),
                    ),
                    Open(i),
                ));
            }
            self.pool.replace(true, self.scan, jobs);
            RestoreDC(c.dc, save);
            if self.max > 0 {
                let size = ((h - 160) * (h - 160) / (h - 160 + self.max)).max(24);
                c.fill(
                    Box2(
                        w - 11,
                        155 + ((h - 160 - size) as i64 * self.scroll as i64 / self.max as i64)
                            as i32,
                        5,
                        size,
                    ),
                    0x575766,
                    3,
                )
            }
        }
        if let Some(menu) = self.menu {
            c.hits.clear();
            c.hits.push((Box2(0, 0, w, h), Dismiss));
            c.hits.push((sort_box, Sort));
            c.hits.push((view_box, View));
            let sorting = menu == Sort;
            let left = if sorting { w - 285 } else { w - 240 };
            let top = 143;
            let height = if sorting { 211 } else { 131 };
            c.fill(Box2(left - 1, top - 1, 210, height + 2), 0x454451, 13);
            c.fill(Box2(left, top, 208, height), SIDE, 12);
            c.text(
                Box2(left + 16, top + 6, 175, 32),
                if sorting { "Sort by" } else { "Gallery view" },
                -13,
                MUTED,
                false,
            );
            let labels: &[&str] = if sorting {
                &["Newest first", "Oldest first", "Name A–Z", "Folder order"]
            } else {
                &["Grid", "Tiles"]
            };
            for (i, label) in labels.iter().enumerate() {
                let y = top + 41 + i as i32 * 40;
                let (act, active) = if sorting {
                    let n = (i as u8 + 1) % 4;
                    (Order(n), self.sort == n)
                } else {
                    (Style(i == 1), self.tiles == (i == 1))
                };
                let row = Box2(left + 7, y, 194, 37);
                if active || self.hover == Some(act) {
                    c.fill(row, if active { 0x39324f } else { CARD }, 7)
                }
                c.text(
                    Box2(left + 18, y, 145, 37),
                    label,
                    -14,
                    if active { LILAC } else { WHITE },
                    false,
                );
                if active {
                    c.text(Box2(left + 165, y, 30, 37), "\u{e73e}", 14, LILAC, true)
                }
                c.hits.push((row, act))
            }
        }
        if self.help {
            c.hits.clear();
            c.hits.push((Box2(0, 0, w, h), CloseHelp));
            let l = w / 2 - 225;
            let t = h / 2 - 220;
            c.fill(Box2(l - 1, t - 1, 452, 442), 0x555268, 16);
            c.fill(Box2(l, t, 450, 440), SIDE, 16);
            c.text(
                Box2(l + 28, t + 16, 330, 42),
                "Keyboard shortcuts",
                -22,
                WHITE,
                false,
            );
            c.btn(Box2(l + 390, t + 18, 36, 36), CloseHelp, "\u{e711}", 0);
            for (i, (key, action)) in [
                ("Ctrl + O  /  Ctrl + L", "Open file  /  Add folder"),
                ("Ctrl + F", "Search library"),
                ("F  /  I  /  E", "Favorite  /  Info  /  Explorer"),
                ("←   →", "Previous  /  Next"),
                ("F11  /  Double-click", "Toggle full screen"),
                ("F5", "Start or stop slideshow"),
                ("Space  /  M", "Play or pause  /  Mute"),
                ("Ctrl + ← →  /  ↑ ↓", "Seek 5 seconds  /  Volume"),
                ("Wheel  /  Drag", "Zoom  /  Pan"),
                ("0  /  1", "Fit  /  Actual pixels"),
                ("Esc", "Exit full screen or viewer"),
            ]
            .iter()
            .enumerate()
            {
                let y = t + 64 + 33 * i as i32;
                c.text(Box2(l + 28, y, 165, 34), key, -14, LILAC, false);
                c.text(Box2(l + 200, y, 240, 34), action, 14, WHITE, false)
            }
        }
    }
    unsafe fn viewer(&mut self, c: &mut Canvas, w: i32, h: i32) {
        let full = self.full.is_some();
        let pad = if full { 0 } else { TOP };
        let bottom = if full { 0 } else { BOTTOM };
        self.view = Box2(0, c.px(pad), c.px(w), c.px(h - pad - bottom).max(1));
        let Box2(_, top, vw, vh) = self.view;
        let k = self.ratio();
        if let Some(p) = &self.pic {
            let (a, b) = (
                (p.w as f64 * k).round() as i32,
                (p.h as f64 * k).round() as i32,
            );
            let (mx, my) = (((a - vw + 1) / 2).max(0), ((b - vh + 1) / 2).max(0));
            self.pan = (self.pan.0.clamp(-mx, mx), self.pan.1.clamp(-my, my));
            let dest = Box2(
                (vw - a) / 2 + self.pan.0,
                top + (vh - b) / 2 + self.pan.1,
                a,
                b,
            );
            let fitted = self.scaled.as_ref().filter(|v| v.w == a && v.h == b);
            if self.info
                || (a < p.w && b < p.h && fitted.is_none() && a as i64 * b as i64 <= 16_000_000)
            {
                self.hdr.hide()
            } else {
                self.hdr.update(
                    self.serial,
                    self.current.as_ref().unwrap(),
                    fitted.unwrap_or(p),
                    dest,
                    self.view,
                );
            }
            if a > 0 && b > 0 && a < p.w && b < p.h && a as i64 * b as i64 <= 16_000_000 {
                if self.requested != (a, b) {
                    self.requested = (a, b);
                    self.pool.scale(self.serial, p.clone(), a, b)
                }
                if let Some(cache) = self.scaled.as_ref().filter(|v| v.w == a && v.h == b) {
                    c.image(cache, dest)
                } else {
                    // Temporary source draw while Lanczos runs off-thread.
                    SetStretchBltMode(c.dc, COLORONCOLOR);
                    c.image(p, dest);
                }
            } else {
                c.image(p, dest)
            }
        } else if let Some(p) = &self.preview {
            let r = (vw as f64 / p.w as f64).min(vh as f64 / p.h as f64);
            let (a, b) = ((p.w as f64 * r) as i32, (p.h as f64 * r) as i32);
            c.image(p, Box2((vw - a) / 2, top + (vh - b) / 2, a, b));
        }
        if self.load_failed {
            let y = pad + 16;
            c.fill(Box2(16, y, 260, 36), BG, 8);
            c.text(Box2(28, y, 146, 36), &self.err, 14, MUTED, false);
            c.btn(Box2(180, y + 2, 94, 32), Retry, "Retry   R", 3);
        }
        if !self.err.is_empty() && self.pic.is_some() {
            c.fill(Box2(16, pad + 16, 270, 36), SIDE, 8);
            c.text(Box2(16, pad + 16, 270, 36), &self.err, 14, WHITE, true)
        }
        if self.info && self.player.is_none() {
            let p = self.current.as_ref().unwrap();
            let (time, size) = self
                .list
                .get(self.index)
                .filter(|&&i| &self.files[i] == p)
                .map(|&i| self.metadata[i])
                .unwrap_or_default();
            let stamp = FILETIME {
                dwLowDateTime: time as u32,
                dwHighDateTime: (time >> 32) as u32,
            };
            let mut local = FILETIME::default();
            let mut dt = SYSTEMTIME::default();
            let modified = if time != 0
                && FileTimeToLocalFileTime(&stamp, &mut local).is_ok()
                && FileTimeToSystemTime(&local, &mut dt).is_ok()
            {
                format!(
                    "{:04}-{:02}-{:02}   {:02}:{:02}",
                    dt.wYear, dt.wMonth, dt.wDay, dt.wHour, dt.wMinute
                )
            } else {
                "—".into()
            };
            let l = w - 342;
            let t = pad + 16;
            c.fill(Box2(l - 1, t - 1, 327, 364), 0x49455b, 14);
            c.fill(Box2(l, t, 325, 362), SIDE, 14);
            c.text(
                Box2(l + 20, t + 10, 224, 42),
                "File details",
                -19,
                WHITE,
                false,
            );
            c.btn(Box2(l + 275, t + 12, 34, 34), Details, "\u{e711}", 0);
            let dims = self
                .pic
                .as_ref()
                .map(|im| format!("{} × {} px   ·   {:.2} MB", im.w, im.h, size as f64 / 1e6))
                .unwrap_or("Loading…".into());
            for (i, (label, value)) in [
                ("Name", name(p)),
                ("Dimensions and size", dims),
                ("Modified", modified),
                ("Folder", p.parent().unwrap_or(p).display().to_string()),
            ]
            .iter()
            .enumerate()
            {
                let y = t + 56 + i as i32 * 60;
                c.text(Box2(l + 20, y, 285, 20), label, 13, MUTED, false);
                c.text(Box2(l + 20, y + 20, 285, 26), value, -15, WHITE, false)
            }
            c.btn(
                Box2(l + 20, t + 305, 285, 37),
                Reveal,
                "Show in File Explorer",
                3,
            )
        }
        if full {
            return;
        }
        c.fill(Box2(0, 0, w + 1, TOP), BG, 0);
        c.tint(Box2(0, h - BOTTOM, w + 1, BOTTOM + 1));
        c.btn(Box2(9, 7, 34, 34), Back, "\u{e72b}", 0);
        let path = self.current.as_ref().unwrap();
        let title = name(path);
        let available = w - 481;
        c.text(Box2(53, 4, available, 21), &title, -14, WHITE, false);
        c.text(
            Box2(53, 24, available + 24, 18),
            &path.parent().unwrap_or(path).to_string_lossy(),
            12,
            MUTED,
            false,
        );
        if self.pic.is_none() && self.player.is_none() && !self.load_failed {
            let mut measure = SIZE::default();
            let old = SelectObject(
                c.dc,
                (*c.fonts.get(&(-14, false)).unwrap_or(&HFONT::default())).into(),
            );
            GetTextExtentPoint32W(
                c.dc,
                &title.encode_utf16().collect::<Vec<_>>(),
                &mut measure,
            );
            SelectObject(c.dc, old);
            self.spinner_x = c.px(68) + measure.cx.min(c.px(available));
            self.draw_ring(c.dc)
        }
        let fav = self.stars.contains(path);
        c.text(
            Box2(w - 398, 7, 96, 34),
            &format!("{} / {}", self.index + 1, self.list.len().max(1)),
            13,
            MUTED,
            true,
        );
        c.btn(
            Box2(w - 300, 7, 32, 34),
            Star,
            if fav { "\u{eb52}" } else { "\u{eb51}" },
            if fav { 1 } else { 0 },
        );
        if self.player.is_none() {
            c.btn(
                Box2(w - 264, 7, 32, 34),
                Details,
                "\u{e946}",
                if self.info { 1 } else { 0 },
            );
        }
        c.btn(
            Box2(w - 227, 8, 96, 32),
            Slide,
            if self.slide {
                "Stop slides"
            } else {
                "Slideshow"
            },
            if self.slide { 1 } else { 3 },
        );
        c.btn(Box2(w - 129, 8, 31, 32), Speed, "\u{e70d}", 3);
        c.btn(Box2(w - 91, 8, 78, 32), Full, "\u{e740}", 0);
        let y = h - 37;
        c.btn(Box2(11, y, 36, 32), Prev, "\u{e76b}", 0);
        c.btn(Box2(51, y, 36, 32), Next, "\u{e76c}", 0);
        if let Some(p) = &self.pic {
            c.text(
                Box2(102, y, 150, 32),
                &format!("{} × {}", p.w, p.h),
                14,
                MUTED,
                false,
            );
            if self.hdr.available() {
                c.btn(
                    Box2(277, y, 94, 32),
                    Hdr,
                    if !self.hdr.enabled {
                        "HDR off"
                    } else if self.hdr.active {
                        "HDR"
                    } else {
                        "Auto HDR"
                    },
                    if self.hdr.active { 1 } else { 3 },
                );
            }
            c.btn(Box2(w - 350, y, 40, 32), Out, "\u{e738}", 0);
            c.text(
                Box2(w - 310, y, 78, 32),
                &format!("{:.0}%", k * 100.),
                -14,
                WHITE,
                true,
            );
            c.btn(Box2(w - 232, y, 40, 32), In, "\u{e710}", 0);
            c.btn(
                Box2(w - 174, y, 70, 32),
                Fit,
                "Fit",
                if self.zoom == 0. { 1 } else { 3 },
            );
            c.btn(
                Box2(w - 96, y, 76, 32),
                Actual,
                "1 : 1",
                if self.zoom == 1. { 1 } else { 3 },
            );
        } else if let Some(v) = &self.player {
            c.btn(
                Box2(125, y, 44, 32),
                Play,
                if v.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_PLAYING) {
                    "\u{e769}"
                } else {
                    "\u{e768}"
                },
                2,
            );
            let (pos, total) = self.times();
            let len = w - 465;
            c.fill(Box2(192, y + 14, len, 5), 0x494955, 2);
            c.fill(
                Box2(
                    192,
                    y + 14,
                    (len as f64 * pos as f64 / total.max(1) as f64) as _,
                    5,
                ),
                LILAC,
                2,
            );
            c.hits.push((Box2(192, y, len, 32), Seek));
            let time = |x: i64| format!("{}:{:02}", x / 600000000, x / 10000000 % 60);
            c.text(
                Box2(w - 270, y, 154, 32),
                &format!("{} / {}", time(pos), time(total)),
                14,
                WHITE,
                true,
            );
            c.text(
                Box2(w - 115, y, 50, 32),
                &format!("{:.0}%", v.GetVolume().unwrap_or(1.) * 100.),
                13,
                MUTED,
                true,
            );
            c.btn(
                Box2(w - 64, y, 44, 32),
                Mute,
                if v.GetMute().unwrap_or_default().as_bool() {
                    "\u{e74f}"
                } else {
                    "\u{e767}"
                },
                0,
            )
        }
    }
}
use windows::Win32::{
    Storage::FileSystem::FileTimeToLocalFileTime, System::Time::FileTimeToSystemTime,
};
