//! Native popups run a nested message loop. Never hold an App borrow while tracking.
use super::*;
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
