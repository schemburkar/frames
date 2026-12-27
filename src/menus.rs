//! Native popups run a nested message loop. Never hold an App borrow while tracking.
use super::*;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};

struct Popup {
    labels: Vec<String>,
    checked: Option<usize>,
    scale: f64,
}
thread_local! { static ACTIVE:RefCell<Option<Popup>>=const { RefCell::new(None) }; }

// Use stable IDs rather than exposing pointers to the native menu loop.
pub unsafe fn message(msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    ACTIVE.with_borrow(|active| {
        let popup = active.as_ref()?;
        if msg == WM_MENUCHAR {
            let ch = char::from_u32(w.0 as u16 as u32)?;
            let i = popup.labels.iter().position(|label| {
                label
                    .split_once('&')
                    .and_then(|(_, s)| s.chars().next())
                    .is_some_and(|key| key.eq_ignore_ascii_case(&ch))
            })?;
            return Some(LRESULT(((MNC_EXECUTE as isize) << 16) | i as isize));
        }
        if w.0 != 0 || l.0 == 0 {
            return None;
        }
        if msg == WM_MEASUREITEM {
            let item = &mut *(l.0 as *mut MEASUREITEMSTRUCT);
            if item.CtlType != ODT_MENU {
                return None;
            }
            let label = popup.labels.get(item.itemID.checked_sub(1)? as usize)?;
            item.itemWidth =
                (if popup.checked.is_some() { 148. } else { 232. } * popup.scale).round() as u32;
            item.itemHeight =
                (if label.is_empty() { 11. } else { 40. } * popup.scale).round() as u32;
        } else if msg == WM_DRAWITEM {
            let item = &*(l.0 as *const DRAWITEMSTRUCT);
            if item.CtlType != ODT_MENU {
                return None;
            }
            let i = item.itemID.checked_sub(1)? as usize;
            let label = popup.labels.get(i)?;
            let icon = if popup.checked.is_some() {
                if popup.checked == Some(i) {
                    "\u{e73e}"
                } else {
                    ""
                }
            } else {
                match i {
                    0 if label.contains("screen") => "\u{e740}",
                    0 => "\u{e890}",
                    1 => "\u{e8a7}",
                    3 if label.starts_with("Remove") => "\u{eb52}",
                    3 => "\u{eb51}",
                    4 => "\u{e8b7}",
                    _ => "",
                }
            };
            #[cfg(test)]
            PAINTED.with(|mask| mask.set(mask.get() | (1 << i)));
            ui::popup_row(
                item.hDC,
                item.rcItem,
                popup.scale,
                &label.replace('&', ""),
                icon,
                item.itemState.0 & ODS_SELECTED.0 != 0,
                popup.checked == Some(i),
            );
        } else {
            return None;
        }
        Some(LRESULT(1))
    })
}
unsafe fn choose(h: HWND, point: POINT, options: &[&str], checked: Option<usize>) -> Option<usize> {
    let menu = CreatePopupMenu().ok()?;
    for (i, label) in options.iter().enumerate() {
        let flags = if label.is_empty() {
            MF_SEPARATOR
        } else if Some(i) == checked {
            MF_CHECKED
        } else {
            MF_STRING
        };
        if AppendMenuW(menu, flags, i + 1, &HSTRING::from(*label)).is_err() {
            DestroyMenu(menu);
            return None;
        }
    }
    let brush = CreateSolidBrush(ui::menu_background());
    let info = MENUINFO {
        cbSize: size_of::<MENUINFO>() as u32,
        fMask: MIM_BACKGROUND | MIM_STYLE,
        dwStyle: MNS_NOCHECK,
        hbrBack: brush,
        ..Default::default()
    };
    SetMenuInfo(menu, &info);
    let previous = ACTIVE.replace(Some(Popup {
        labels: options.iter().map(|s| s.to_string()).collect(),
        checked,
        scale: GetDpiForWindow(h) as f64 / 96.,
    }));
    for (i, label) in options.iter().enumerate() {
        if !label.is_empty() {
            let row = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE,
                fType: MFT_OWNERDRAW,
                ..Default::default()
            };
            SetMenuItemInfoW(menu, i as u32, true, &row);
        }
    }
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        None,
        h,
        None,
    )
    .0;
    DestroyMenu(menu);
    ACTIVE.replace(previous);
    DeleteObject(brush.into());
    (id as usize).checked_sub(1)
}

pub unsafe fn interval(h: HWND) {
    let Some((mut point, selected)) = APP.with_borrow(|v| {
        let a = v.as_ref()?;
        let (b, _) = a.hits.iter().find(|(_, action)| *action == Act::Slide)?;
        Some((
            POINT {
                x: (b.0 as f64 * a.scale) as _,
                y: ((b.1 + b.3 + 3) as f64 * a.scale) as _,
            },
            SLIDE_TIMES.iter().position(|s| *s == a.interval),
        ))
    }) else {
        return;
    };
    ClientToScreen(h, &mut point);
    let labels = SLIDE_TIMES.map(|s| format!("{s} seconds"));
    let choice = choose(h, point, &labels.each_ref().map(String::as_str), selected);
    APP.with_borrow_mut(|v| {
        if let Some(a) = v {
            if let Some(&s) = choice.and_then(|i| SLIDE_TIMES.get(i)) {
                a.interval = s;
                if a.slide {
                    a.started = Instant::now()
                }
            }
            a.hover = None;
            a.repaint();
        }
    })
}

pub unsafe fn context(h: HWND, point: POINT) -> bool {
    let mut client = point;
    ScreenToClient(h, &mut client);
    let Some((path, starred, viewer)) = APP.with(|cell| {
        let holder = cell.try_borrow().ok()?;
        let a = holder.as_ref()?;
        if a.menu.is_some() || a.help {
            return None;
        }
        let path = if let Some(p) = &a.current {
            if !a.view.has(client.x, client.y) {
                return None;
            }
            p
        } else {
            let x = (client.x as f64 / a.scale) as i32;
            let y = (client.y as f64 / a.scale) as i32;
            let index = a.hits.iter().find_map(|(b, act)| match act {
                Act::Open(i) if b.has(x, y) => Some(*i),
                _ => None,
            })?;
            a.files.get(*a.list.get(index)?)?
        };
        Some((path.clone(), a.stars.contains(path), a.current.is_some()))
    }) else {
        return false;
    };
    let labels = [
        if viewer { "&View full screen" } else { "&View" },
        "Open in &new window",
        "",
        if starred {
            "Remove from &favorites"
        } else {
            "Add to &favorites"
        },
        "Show in &Explorer",
    ];
    let choice = choose(h, point, &labels, None);
    APP.with_borrow_mut(|v| {
        if let Some(a) = v {
            match choice {
                Some(0) if viewer => {
                    if a.full.is_none() {
                        a.act(Act::Full)
                    }
                }
                Some(0) => {
                    if let Some(i) = a.list.iter().position(|&i| a.files[i] == path) {
                        a.act(Act::Open(i))
                    }
                }
                Some(1) => {
                    if std::env::current_exe()
                        .and_then(|exe| std::process::Command::new(exe).arg(&path).spawn())
                        .is_err()
                    {
                        a.err = "Could not open a new window".into()
                    }
                }
                Some(3) => a.toggle_favorite(&path),
                Some(4) => a.reveal(&path),
                _ => {}
            }
            a.hover = None;
            a.repaint()
        }
    });
    true
}

#[cfg(test)]
thread_local! { static PAINTED:std::cell::Cell<u32> = const {std::cell::Cell::new(0)}; }

#[test]
#[ignore = "Shows and dismisses native Windows popups"]
fn popup_rendering() {
    unsafe extern "system" fn close(_: HWND, _: u32, _: usize, _: u32) {
        EndMenu();
    }
    unsafe {
        let class = w!("Frames.PopupTest");
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        });
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Frames popup test"),
            WS_POPUP,
            0,
            0,
            800,
            600,
            None,
            None,
            Some(instance),
            None,
        )
        .unwrap();
        for (labels, checked, mask) in [
            (
                vec![
                    "&View",
                    "Open in &new window",
                    "",
                    "Remove from &favorites",
                    "Show in &Explorer",
                ],
                None,
                0b11011,
            ),
            (
                vec!["3 seconds", "5 seconds", "10 seconds", "15 seconds"],
                Some(0),
                0b1111,
            ),
        ] {
            PAINTED.set(0);
            let timer = SetTimer(Some(h), 99, 200, Some(close));
            assert_ne!(timer, 0);
            choose(h, POINT { x: 50, y: 50 }, &labels, checked);
            KillTimer(Some(h), timer);
            assert_eq!(PAINTED.get(), mask);
            assert!(ACTIVE.with_borrow(Option::is_none));
        }
        DestroyWindow(h);
    }
}
