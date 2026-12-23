use crate::actions::{About, ToggleAltSpeed};
use crate::icons::icon;
use crate::theme::{TEXT_META, Theme, tabular};
use crate::toolbar::alt_speed_hint;
use crate::workspace::{Workspace, draws_title};
use gpui::prelude::*;
use gpui::*;
use gpui_component::tooltip::Tooltip;
use ztorrent_core::fmt;

impl Workspace {
    pub fn render_status_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // The title has the version and the update; without one they go here.
        let titled = draws_title(window);
        let p = Theme::get(cx).clone();
        let g = &self.state.globals;
        let pill = || {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(20.))
                .px(px(10.))
                .rounded(px(5.))
        };
        let dot = |c: Hsla| div().size(px(8.)).rounded_full().bg(c).flex_none();

        let dht = if g.dht_enabled {
            if g.dht_ready {
                pill()
                    .pl_0()
                    .child(dot(p.ok))
                    .child(format!("DHT: {} nodes", g.dht_nodes))
            } else {
                pill().pl_0().child(dot(p.warn)).child("DHT: starting")
            }
        } else {
            pill().pl_0().child(dot(p.err)).child("DHT: disabled")
        };

        let alt = self.state.settings.alt_speed_enabled;
        let hint = alt_speed_hint(alt);
        let (alt_bg, alt_fg) = if alt {
            (p.warn_soft, p.warn)
        } else {
            (gpui::transparent_black(), p.ink_dim)
        };
        let alt_pill = pill()
            .id("sb-alt")
            .gap(px(7.))
            .bg(alt_bg)
            .text_color(alt_fg)
            .when(alt, |d| d.font_weight(FontWeight::MEDIUM))
            .child(icon("alt-speed", 13., alt_fg))
            .child(self.state.speed_cap_label())
            .hover(move |s| {
                if alt {
                    s
                } else {
                    s.bg(p.hover).text_color(p.ink)
                }
            })
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleAltSpeed), cx));

        let version = self.version.clone();
        let brand = pill()
            .id("sb-brand")
            .hover(|s| s.opacity(1.0).bg(p.hover))
            .child(crate::icons::bold_icon("logo", 14., p.ink))
            .child(version.clone())
            .tooltip(move |window, cx| {
                Tooltip::new(format!("ztorrent {version} -- About ztorrent")).build(window, cx)
            })
            .on_click(|_, window, cx| window.dispatch_action(Box::new(About), cx));

        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.))
            .px(px(14.))
            .text_size(TEXT_META)
            .text_color(p.ink_dim)
            .bg(p.chrome)
            .border_t_1()
            .border_color(p.line)
            .font_features(tabular())
            .child(dht)
            .child(pill().child(crate::widgets::count(
                self.state.rows.len() as u64,
                "torrent",
                "torrents",
            )))
            .child(div().flex_1())
            .when(!titled, |d| {
                d.children(self.render_update_pill(cx))
            })
            .child(alt_pill)
            .child(
                pill()
                    .child(icon("down", 13., p.down))
                    .child(fmt::speed(g.download_speed, false))
                    .child(
                        div()
                            .text_color(p.ink_faint)
                            .child(format!("· {}", fmt::bytes(g.downloaded as f64, false))),
                    ),
            )
            .child(
                pill()
                    .child(icon("up", 13., p.up))
                    .child(fmt::speed(g.upload_speed, false))
                    .child(
                        div()
                            .text_color(p.ink_faint)
                            .child(format!("· {}", fmt::bytes(g.uploaded as f64, false))),
                    ),
            )
            .when(!titled, |d| d.child(brand))
    }

    /// The update pill. Anything the user has not asked about -- an idle check,
    /// a check that came back with nothing -- shows nothing at all.
    /// The slim title, centred: the mark, the name and version. An
    /// update follows the version as "→ next" in the accent, so the title
    /// itself carries the news. A click opens a menu of what is worth doing
    /// from here.
    pub fn render_title_strip(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        use ztorrent_core::update::UpdateState;
        let p = Theme::get(cx).clone();
        let version = self.version.clone();
        let hover = p.hover;
        // Only the part after the version: "→ 0.8.1", with progress or a nudge.
        let next = self.update.as_ref().and_then(|u| {
            let v = u.version.clone().unwrap_or_default();
            match u.state {
                UpdateState::Available | UpdateState::Staging => {
                    Some((format!("→ {v}"), "download"))
                }
                UpdateState::Downloading => {
                    let pct = if u.size > 0 {
                        (u.received as f64 / u.size as f64 * 100.0).round() as u64
                    } else {
                        0
                    };
                    Some((format!("→ {v} · {pct}%"), "download"))
                }
                UpdateState::Ready => Some((format!("→ {v} · restart to update"), "restart")),
                _ => None,
            }
        });
        let open_menu = |id: &'static str, cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex()
                .items_center()
                .h(px(22.))
                .rounded(px(5.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.show_title_menu(ev.position, window, cx);
                    }),
                )
        };
        let name = open_menu("title-brand", cx)
            .debug_selector(|| "title-brand".into())
            .gap(px(6.))
            .px(px(8.))
            .hover(move |s| s.bg(hover))
            .child(crate::icons::bold_icon("logo", 15., p.accent_hover))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.ink)
                    .child("ztorrent"),
            )
            .child(
                div()
                    .text_color(p.ink_faint)
                    .font_features(tabular())
                    .child(version.clone()),
            );
        // The update hangs off the right of the version, outside the centred
        // name, so the title does not shift when one turns up.
        let update = next.map(|(text, ic)| {
            div().absolute().top_0().left(relative(1.)).child(
                open_menu("title-update", cx)
                    .gap(px(5.))
                    .px(px(6.))
                    .whitespace_nowrap()
                    .text_color(p.accent)
                    .font_weight(FontWeight::MEDIUM)
                    .font_features(tabular())
                    .hover(move |s| s.bg(hover))
                    .child(text)
                    .child(icon(ic, 12., p.accent)),
            )
        });
        let strip = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(div().relative().child(name).children(update));
        let strip = if cfg!(target_os = "macos") {
            strip.on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count >= 2 {
                    window.titlebar_double_click()
                } else {
                    window.start_window_move()
                }
            })
        } else if cfg!(windows) {
            // Windows moves, maximises and snaps the window by itself.
            strip.window_control_area(WindowControlArea::Drag)
        } else {
            // The desktop takes the mouse over once a move starts, so it starts
            // when the mouse moves: a double click never would arrive otherwise.
            strip
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, _| {
                        this.title_held = ev.click_count == 1;
                        if ev.click_count == 2 {
                            window.zoom_window();
                        }
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, _| {
                    if std::mem::take(&mut this.title_held) && ev.pressed_button == Some(MouseButton::Left) {
                        window.start_window_move();
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.title_held = false))
                .on_mouse_down(MouseButton::Right, |ev, window, _| window.show_window_menu(ev.position))
        };
        div()
            .relative()
            .flex_none()
            .h(px(30.))
            .bg(p.chrome)
            .text_size(TEXT_META)
            .child(strip)
            // Above the dialogs, so the window can be closed while one is open.
            .when(!cfg!(target_os = "macos"), |d| {
                d.child(deferred(
                    div().absolute().top_0().right_0().h_full().child(self.window_buttons(window, cx)),
                ))
            })
    }

    /// Minimise, maximise and close, for the platforms whose title bar is all ours.
    fn window_buttons(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Theme::get(cx).clone();
        let can = window.window_controls();
        let button = |id: &'static str, glyph: &'static str, area: WindowControlArea| {
            let close = area == WindowControlArea::Close;
            // The red Windows itself uses.
            let (over, held) = if close { (rgb(0xc42b1c).into(), rgb(0xb3271c).into()) } else { (p.hover, p.pressed) };
            div()
                .id(id)
                .debug_selector(move || id.into())
                .group(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(if cfg!(windows) { 46. } else { 38. }))
                .h_full()
                // Nothing under a button may take its click for a drag.
                .occlude()
                .hover(move |s| s.bg(over))
                .active(move |s| s.bg(held))
                .child(
                    svg()
                        .path(format!("icons/window-{glyph}.svg"))
                        .size(px(14.))
                        .text_color(p.ink_dim)
                        .group_hover(id, move |s| s.text_color(if close { white() } else { p.ink })),
                )
                .map(|d| {
                    if cfg!(windows) {
                        // Windows does the rest, down to the snap layouts on maximise.
                        return d.window_control_area(area);
                    }
                    d.on_click(move |_, window, _| match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Max => window.zoom_window(),
                        _ => window.remove_window(),
                    })
                })
        };
        let max = if window.is_maximized() { "restore" } else { "maximize" };
        div()
            .flex()
            .h_full()
            .when(can.minimize, |d| d.child(button("win-min", "minimize", WindowControlArea::Min)))
            .when(can.maximize, |d| d.child(button("win-max", max, WindowControlArea::Max)))
            .child(button("win-close", "close", WindowControlArea::Close))
    }

    /// What the title offers: the update when there is one, a check for one,
    /// this version's notes, the download folder and the settings.
    pub(crate) fn show_title_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::actions::{
            CheckForUpdates, InstallUpdate, OpenDownloadFolder, Preferences, WhatsNew,
        };
        use gpui_component::native_menu::NativeMenu;
        use ztorrent_core::update::UpdateState;
        let mut menu = NativeMenu::new();
        if let Some(u) = &self.update {
            let v = u.version.clone().unwrap_or_default();
            let item = match u.state {
                UpdateState::Available => Some(format!("Download ztorrent {v}")),
                UpdateState::Ready => Some(format!("Restart to Update to {v}")),
                _ => None,
            };
            if let Some(item) = item {
                menu = menu.menu(item, Box::new(InstallUpdate)).separator();
            }
        }
        menu = menu
            .menu("Check for Updates…", Box::new(CheckForUpdates))
            .menu(
                format!("What's New in {}", self.version),
                Box::new(WhatsNew),
            )
            .separator()
            .menu("Open Download Folder", Box::new(OpenDownloadFolder))
            .menu("Settings…", Box::new(Preferences));
        // On macOS this is in the app's own menu.
        if !cfg!(target_os = "macos") {
            menu = menu.separator().menu("About ztorrent", Box::new(About));
        }
        menu.show(at, window, cx);
    }

    fn render_update_pill(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use ztorrent_core::update::{UpdateState, UpdateStep};
        let p = Theme::get(cx).clone();
        let u = self.update.as_ref()?;
        let version = u.version.clone().unwrap_or_default();
        // (text, clickable, ready, busy)
        let (text, act, ready, busy) = match u.state {
            UpdateState::Checking if u.manual => {
                ("Checking for updates…".to_string(), false, false, true)
            }
            UpdateState::Available => (format!("Update available · {version}"), true, false, false),
            UpdateState::Downloading => {
                let pct = if u.size > 0 {
                    (u.received as f64 / u.size as f64 * 100.0).round() as u64
                } else {
                    0
                };
                (format!("Downloading update · {pct}%"), false, false, true)
            }
            UpdateState::Staging => ("Preparing update…".to_string(), false, false, true),
            UpdateState::Ready => (format!("Restart to update · {version}"), true, true, false),
            // A download that died is the one failure that left something half-done.
            UpdateState::Error if u.error_from == Some(UpdateStep::Download) => {
                ("Update download failed".to_string(), true, false, false)
            }
            _ => return None,
        };
        // An update on offer or waiting for a restart wears the accent, so it
        // catches the eye in the title.
        let offer = ready || matches!(u.state, UpdateState::Available);
        let (bg, fg) = if offer {
            (p.accent_soft, p.accent)
        } else {
            (gpui::transparent_black(), p.ink_dim)
        };
        let hover = p.hover;
        let pill = div()
            .id("sb-update")
            .debug_selector(|| "sb-update".into())
            .flex()
            .items_center()
            .gap(px(7.))
            .h(px(22.))
            .px(px(10.))
            .rounded(px(5.))
            .bg(bg)
            .text_color(fg)
            .when(offer, |d| d.font_weight(FontWeight::MEDIUM))
            .child(div().when(busy, |d| d.opacity(0.6)).child(icon(
                if ready { "restart" } else { "download" },
                13.,
                fg,
            )))
            .child(text)
            .when(act, |d| {
                d.cursor_pointer()
                    .hover(move |s| if offer { s.opacity(0.85) } else { s.bg(hover) })
                    .on_click(cx.listener(|this, _, window, cx| this.on_update_click(window, cx)))
            });
        Some(pill.into_any_element())
    }
}
