//! The ztorrent window, on GPUI.

mod actions;
mod assets;
#[cfg(test)]
mod behavior;
mod bridge;
mod detail;
pub mod dialogs;
mod grid;
mod icons;
mod menus;
mod platform;
mod progress;
mod rows;
mod sidebar;
mod state;
mod status_bar;
mod theme;
mod toolbar;
mod widgets;
mod workspace;

use gpui::*;
use gpui_component::Root;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use ztorrent_core::command::{Bootstrap, Command};
use ztorrent_core::{Event, Settings};

/// Traces the window's own flow to stderr when ZTORRENT_DEBUG_UI is set.
pub fn debug(message: String) {
    if std::env::var_os("ZTORRENT_DEBUG_UI").is_some() {
        eprintln!("[ui] {message}");
    }
}

pub struct RunOptions {
    pub commands: flume::Sender<Command>,
    pub events: flume::Receiver<Event>,
    pub updates: flume::Sender<ztorrent_core::update::UpdateCommand>,
    pub update_events: flume::Receiver<ztorrent_core::update::UpdateStatus>,
    /// Torrents handed to the app from outside: argv, a second launch, Finder.
    pub opens: (flume::Sender<String>, flume::Receiver<String>),
    pub version: String,
    pub args: Vec<String>,
}

/// Where the four sample torrents are: beside the executable in a packaged
/// build, in the repository in a development one.
pub fn samples_dir() -> PathBuf {
    let dev = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../sample-torrents"
    ));
    if cfg!(debug_assertions) && dev.exists() {
        return dev;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    for candidate in [
        dir.join("../Resources/sample-torrents"),
        dir.join("sample-torrents"),
        dir.join("../share/ztorrent/sample-torrents"),
    ] {
        if candidate.exists() {
            return candidate;
        }
    }
    dev
}

/// Keeps gpui-component's widgets in the same palette as ztorrent's own views.
///
/// Its theme is not patched after the fact -- `Theme::change` derives several
/// layers from the active config, and a colour set afterwards reaches only some
/// of them. Instead Classic and Graphite are installed as its light and dark
/// configs, and the change is made through them.
pub fn apply_theme(settings: &Settings, cx: &mut App) {
    use gpui_component::theme::{Theme as ComponentTheme, ThemeConfig, ThemeMode};
    use std::rc::Rc;

    fn hex(c: Hsla) -> SharedString {
        let r: Rgba = c.into();
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}{:02x}", b(r.r), b(r.g), b(r.b), b(r.a)).into()
    }
    fn config(p: &theme::Palette, dark: bool) -> Rc<ThemeConfig> {
        let mut c = ThemeConfig::default();
        c.name = if dark {
            "ztorrent Graphite"
        } else {
            "ztorrent Classic"
        }
        .into();
        c.mode = if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        c.font_size = Some(13.0);
        c.font_family = Some(theme::SANS.into());
        c.mono_font_family = Some(theme::MONO.into());
        c.radius = Some(6);
        c.radius_lg = Some(10);
        let k = &mut c.colors;
        let white = hex(gpui::white());
        k.background = Some(hex(p.bg));
        k.foreground = Some(hex(p.ink));
        k.border = Some(hex(p.line_hard));
        k.input = Some(hex(p.line_hard));
        k.caret = Some(hex(p.accent));
        k.link = Some(hex(p.accent));
        k.muted_foreground = Some(hex(p.ink_faint));
        k.popover = Some(hex(p.raised));
        k.popover_foreground = Some(hex(p.ink));
        k.accent = Some(hex(p.hover));
        // Drawn by dialogs::render_layer there, within the window's visible edge.
        if cfg!(target_os = "linux") {
            k.overlay = Some("#00000000".into());
        }
        k.accent_foreground = Some(hex(p.ink));
        k.list_active = Some(hex(p.sel_quiet));
        k.primary = Some(hex(p.accent));
        k.primary_hover = Some(hex(p.accent_hover));
        k.primary_active = Some(hex(p.accent_hover));
        k.primary_foreground = Some(white.clone());
        k.button_primary = Some(hex(p.accent));
        k.button_primary_hover = Some(hex(p.accent_hover));
        k.button_primary_active = Some(hex(p.accent_hover));
        k.button_primary_foreground = Some(white);
        Rc::new(c)
    }

    let ours = theme::Theme::for_setting(&settings.theme, &settings.accent);
    let dark = ours.dark;
    platform::set_appearance(dark);
    cx.set_global(ours);
    {
        let t = ComponentTheme::global_mut(cx);
        t.light_theme = config(&theme::Palette::classic().with_accent(&settings.accent, false), false);
        t.dark_theme = config(&theme::Palette::graphite().with_accent(&settings.accent, true), true);
    }
    ComponentTheme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    cx.refresh_windows();
}

fn wait_for<T>(mut rx: futures_channel::oneshot::Receiver<T>) -> Option<T> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match rx.try_recv() {
            Ok(Some(v)) => return Some(v),
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => return None,
        }
    }
    None
}

fn bootstrap(commands: &flume::Sender<Command>) -> Bootstrap {
    let (tx, rx) = futures_channel::oneshot::channel();
    let _ = commands.send(Command::Bootstrap(tx));
    wait_for(rx).unwrap_or_default()
}

/// Who the system thinks is talking to it: the AppUserModelID Windows wants
/// before it will show a toast, and the name Linux puts on one. Set before any
/// window opens or any notification is posted, as the platforms expect.
pub fn set_app_identity(cx: &App) {
    cx.set_app_identity("dev.zaf4.ztorrent", "ztorrent");
}

/// The window as it was left, moved and shrunk to fit the screen it is mostly on:
/// a screen unplugged or scaled since would leave part of it out of reach.
fn on_screen(want: Bounds<Pixels>, screens: &[Bounds<Pixels>]) -> Bounds<Pixels> {
    let shared = |s: &Bounds<Pixels>| {
        let o = s.intersect(&want).size;
        f32::from(o.width).max(0.) * f32::from(o.height).max(0.)
    };
    let Some(s) = screens
        .iter()
        .filter(|s| s.size.width > px(0.) && s.size.height > px(0.))
        .reduce(|a, b| if shared(b) > shared(a) { b } else { a })
    else {
        return want;
    };
    let size = size(
        want.size.width.min(s.size.width),
        want.size.height.min(s.size.height),
    );
    let x = want.origin.x.min(s.right() - size.width).max(s.left());
    let y = want.origin.y.min(s.bottom() - size.height).max(s.top());
    Bounds::new(point(x, y), size)
}

#[cfg(test)]
mod placement_tests {
    use super::on_screen;
    use gpui::{Bounds, Pixels, point, px, size};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn the_window_opens_where_it_can_be_reached() {
        let one = [rect(0., 0., 1280., 752.)];
        // Left where it was when it fits.
        assert_eq!(on_screen(rect(50., 60., 900., 600.), &one), rect(50., 60., 900., 600.));
        // Above the top, and longer than the screen.
        assert_eq!(on_screen(rect(-7., -20., 1293., 765.), &one), rect(0., 0., 1280., 752.));
        // Off the bottom right.
        assert_eq!(on_screen(rect(1000., 700., 900., 600.), &one), rect(380., 152., 900., 600.));
        // It stays on the second screen, and comes back when that is gone.
        let two = [one[0], rect(1280., 0., 1920., 1040.)];
        assert_eq!(on_screen(rect(1400., 50., 900., 600.), &two), rect(1400., 50., 900., 600.));
        assert_eq!(on_screen(rect(1400., 50., 900., 600.), &one), rect(380., 50., 900., 600.));
        assert_eq!(on_screen(rect(5., 5., 900., 600.), &[]), rect(5., 5., 900., 600.));
    }
}

fn open_window(
    boot: Bootstrap,
    version: String,
    events: flume::Receiver<Event>,
    updates: flume::Receiver<ztorrent_core::update::UpdateStatus>,
    opens: flume::Receiver<String>,
    cx: &mut App,
) {
    let size_ = size(px(1180.), px(760.));
    let bounds = match &boot.window {
        Some(w) if w.width >= 820. && w.height >= 480. => {
            let s = size(px(w.width as f32), px(w.height as f32));
            match (w.x, w.y) {
                (Some(x), Some(y)) => Bounds::new(point(px(x as f32), px(y as f32)), s),
                _ => Bounds::centered(None, s, cx),
            }
        }
        _ => Bounds::centered(None, size_, cx),
    };
    let screens: Vec<_> = cx.displays().iter().map(|d| d.visible_bounds()).collect();
    let bounds = on_screen(bounds, &screens);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // The title is drawn by us as a slim strip (status_bar.rs). macOS sets its
        // traffic lights into it; Windows and Linux get buttons of our own.
        titlebar: Some(if cfg!(any(target_os = "macos", windows)) {
            TitlebarOptions {
                title: Some("ztorrent".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(12.), px(10.))),
            }
        } else {
            TitlebarOptions {
                title: Some("ztorrent".into()),
                ..Default::default()
            }
        }),
        window_min_size: Some(size(px(820.), px(480.))),
        // A Linux desktop finds the app's icon by looking for a .desktop file of
        // this name, and both the package and install.sh call it ztorrent.
        app_id: Some(if cfg!(target_os = "linux") { "ztorrent" } else { "dev.zaf4.ztorrent" }.into()),
        // GNOME draws no title bar for an app; asking for ours everywhere keeps
        // the window the same on every desktop that allows it.
        window_decorations: cfg!(target_os = "linux").then_some(WindowDecorations::Client),
        ..Default::default()
    };
    let result = cx.open_window(options, |window, cx| {
        let view = cx
            .new(|cx| workspace::Workspace::new(boot, version, events, updates, opens, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    if let Err(err) = result {
        eprintln!("[ztorrent] could not open the window: {err:#}");
    }
}

pub fn run(options: RunOptions) {
    let RunOptions {
        commands,
        events,
        updates,
        update_events,
        opens,
        version,
        args,
    } = options;
    let (open_tx, open_rx) = opens;
    for arg in args.iter().filter(|a| !a.starts_with('-')) {
        if arg.starts_with("magnet:") || arg.to_ascii_lowercase().ends_with(".torrent") {
            debug(format!("queued from argv: {arg}"));
            let _ = open_tx.send(arg.clone());
        }
    }

    let app = gpui_platform::application().with_assets(assets::Assets);
    let url_tx = open_tx.clone();
    app.on_open_urls(move |urls| {
        for url in urls {
            let _ = url_tx.send(url);
        }
    });

    let (reopen_commands, reopen_version, reopen_events, reopen_updates, reopen_opens) = (
        commands.clone(),
        version.clone(),
        events.clone(),
        update_events.clone(),
        open_rx.clone(),
    );
    app.on_reopen(move |cx| {
        if cx.windows().is_empty() {
            let boot = bootstrap(&reopen_commands);
            open_window(
                boot,
                reopen_version.clone(),
                reopen_events.clone(),
                reopen_updates.clone(),
                reopen_opens.clone(),
                cx,
            );
        }
    });

    app.run(move |cx: &mut App| {
        set_app_identity(cx);
        platform::claim_handlers();
        // GPUI panics when no font resolves, and a minimal Linux install can
        // have none. Noto Sans is on its fallback list, so carrying it means
        // there is always one; a system that has fonts keeps using its own.
        #[cfg(target_os = "linux")]
        {
            let noto: &'static [u8] = include_bytes!("../assets/fonts/NotoSans-Regular.ttf");
            let _ = cx
                .text_system()
                .add_fonts(vec![std::borrow::Cow::Borrowed(noto)]);
        }
        if let Err(err) = cx.text_system().add_fonts(theme::fonts()) {
            eprintln!("[ztorrent] could not load the bundled fonts: {err}");
        }
        gpui_component::init(cx);
        cx.set_global(bridge::Bridge(commands.clone()));
        cx.set_global(bridge::Updates(updates.clone()));
        actions::bind_keys(cx);

        let boot = bootstrap(&commands);
        let _ = updates.send(ztorrent_core::update::UpdateCommand::SetAutomatic(
            boot.settings.auto_update,
        ));
        cx.set_global(dialogs::Library {
            settings: boot.settings.clone(),
            labels: boot.labels.clone(),
        });
        apply_theme(&boot.settings, cx);
        menus::set_menus(&boot.settings, &boot.labels, cx);

        cx.on_action(|_: &actions::Quit, cx| cx.quit());
        let shutdown = commands.clone();
        cx.on_app_quit(move |_| {
            let (tx, rx) = futures_channel::oneshot::channel();
            let _ = shutdown.send(Command::Shutdown(tx));
            async move {
                let _ = rx.await;
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() && !cfg!(target_os = "macos") {
                cx.quit();
            }
        })
        .detach();

        open_window(
            boot,
            version.clone(),
            events.clone(),
            update_events.clone(),
            open_rx.clone(),
            cx,
        );
        cx.activate(true);

        // --action=ztorrent::Preferences dispatches a named action once the window
        // is up (after --action-delay=N seconds, so the first rows can arrive):
        // the hook scripted screenshots and UI checks drive the app with.
        let delay = args
            .iter()
            .find_map(|a| a.strip_prefix("--action-delay="))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let names: Vec<String> = args
            .iter()
            .filter_map(|a| a.strip_prefix("--action="))
            .map(String::from)
            .collect();
        if !names.is_empty() {
            cx.spawn(async move |cx| {
                if delay > 0 {
                    cx.background_executor()
                        .timer(Duration::from_secs(delay))
                        .await;
                }
                let _ = cx.update(|cx| {
                    for name in &names {
                        match cx.build_action(name, None) {
                            Ok(action) => {
                                if let Some(window) = cx.windows().first().copied() {
                                    let _ = window.update(cx, |_, window, cx| {
                                        window.dispatch_action(action, cx)
                                    });
                                }
                            }
                            Err(err) => eprintln!("[ztorrent] unknown action {name}: {err}"),
                        }
                    }
                });
            })
            .detach();
        }
    });
}
