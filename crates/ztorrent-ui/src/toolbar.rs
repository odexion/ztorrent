use crate::actions::{self, accel};
use crate::icons::icon;
use crate::theme::{CONTROL_H, FONT_SIZE, RADIUS, Theme};
use crate::workspace::Workspace;
use gpui::prelude::*;
use gpui::*;
use gpui_component::tooltip::Tooltip;

struct Button {
    act: &'static str,
    hint: String,
    action: Box<dyn Action>,
    enabled: bool,
    active: bool,
}

impl Workspace {
    fn toolbar_buttons(&self) -> Vec<Option<Button>> {
        let n = self.state.selection.len();
        let alt = self.state.settings.alt_speed_enabled;
        let delete_key = if cfg!(target_os = "macos") {
            "⌘⌫".to_string()
        } else {
            "Del".to_string()
        };
        let up = if cfg!(target_os = "macos") {
            "⌘↑"
        } else {
            "Ctrl+Up"
        };
        let down = if cfg!(target_os = "macos") {
            "⌘↓"
        } else {
            "Ctrl+Down"
        };
        let b = |act, name: &str, key: String, action: Box<dyn Action>, enabled| {
            Some(Button {
                act,
                hint: format!("{name}  ({key})"),
                action,
                enabled,
                active: false,
            })
        };
        vec![
            b(
                "add-url",
                "Add Torrent from URL",
                accel("U", false),
                Box::new(actions::AddUrl),
                true,
            ),
            b(
                "create",
                "Create New Torrent",
                accel("N", false),
                Box::new(actions::CreateTorrent),
                true,
            ),
            None,
            b(
                "remove",
                "Remove",
                delete_key,
                Box::new(actions::Remove),
                n > 0,
            ),
            None,
            b(
                "start",
                "Start",
                accel("R", false),
                Box::new(actions::Start),
                n > 0,
            ),
            b(
                "pause",
                "Pause",
                accel("P", false),
                Box::new(actions::Pause),
                n > 0,
            ),
            b(
                "stop",
                "Stop",
                accel(".", false),
                Box::new(actions::Stop),
                n > 0,
            ),
            None,
            b(
                "queue-up",
                "Move Up Queue",
                up.into(),
                Box::new(actions::QueueUp),
                n == 1,
            ),
            b(
                "queue-down",
                "Move Down Queue",
                down.into(),
                Box::new(actions::QueueDown),
                n == 1,
            ),
            None,
            Some(Button {
                act: "alt-speed",
                hint: alt_speed_hint(alt),
                action: Box::new(actions::ToggleAltSpeed),
                enabled: true,
                active: alt,
            }),
        ]
    }

    pub fn render_toolbar(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = Theme::get(cx).clone();
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(48.))
            .px(px(12.))
            .bg(p.chrome)
            .border_b_1()
            .border_color(p.line);

        // The two ways in, as words: what a new user looks for first.
        let text_button = |id: &'static str,
                           label: &'static str,
                           hint: String,
                           action: Box<dyn Action>,
                           primary: bool| {
            // Search Online is outlined in the accent, so it reads as the second
            // button beside Add rather than as a word on the toolbar.
            let (bg, fg, hover) = if primary {
                (p.accent, gpui::white(), p.accent.opacity(0.88))
            } else {
                (p.bg, p.accent, p.accent_soft)
            };
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .h(CONTROL_H)
                .px(px(12.))
                .rounded(RADIUS)
                .bg(bg)
                .text_color(fg)
                .text_size(FONT_SIZE)
                .font_weight(FontWeight::MEDIUM)
                .gap(px(6.))
                .when(!primary, |d| {
                    d.border_1()
                        .border_color(p.accent)
                        .child(crate::icons::bold_icon("search-online", 16., fg))
                })
                .hover(move |s| s.bg(hover))
                .active(move |s| s.opacity(0.85))
                .child(label)
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        };
        bar = bar
            .child(text_button(
                "add-file",
                "+ Add",
                format!("Add Torrent  ({})", accel("O", false)),
                Box::new(actions::AddTorrent),
                true,
            ))
            .child(div().w(px(6.)))
            .child(text_button(
                "globe",
                "Search Online",
                format!("Search Online  ({})", accel("F", true)),
                Box::new(actions::SearchOnline),
                false,
            ))
            .child(div().w(px(4.)));

        // Icons with a short word under each, in full ink: the toolbar reads
        // as buttons, not as faint glyphs.
        for button in self.toolbar_buttons() {
            let Some(button) = button else {
                bar = bar.child(div().w(px(1.)).h(px(28.)).mx(px(6.)).bg(p.line));
                continue;
            };
            let Button {
                act,
                hint,
                action,
                enabled,
                active,
            } = button;
            // Alternate limits take amber, not the soft accent every other toggle
            // wears: it has to read as "you asked for this" from across the room.
            let (bg, fg) = if active {
                (p.warn_soft, p.warn)
            } else {
                (gpui::transparent_black(), p.ink)
            };
            let hover_bg = if active { p.warn_soft } else { p.hover };
            let caption = caption(act);
            let el = div()
                .id(act)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .h(px(42.))
                .min_w(px(44.))
                .px(px(4.))
                .rounded(RADIUS)
                .bg(bg)
                .text_color(fg)
                .child(icon(act, 17., fg))
                .child(div().text_size(crate::theme::TEXT_CAPTION).child(caption))
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx));
            let el = if enabled {
                el.hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(p.pressed))
                    .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
            } else {
                el.opacity(0.45)
            };
            bar = bar.child(el);
        }

        // The name search lives in the list bar, beside what it narrows.
        bar
    }
}

/// Both the toolbar button and the status-bar pill say which way the click goes,
/// so the state is readable without decoding the colour.
pub fn alt_speed_hint(on: bool) -> String {
    let key = accel("L", true);
    if on {
        format!("Alternate speed limits are ON -- click for the normal limits  ({key})")
    } else {
        format!("Alternate Speed Limits  ({key})")
    }
}

/// The word under a toolbar icon; the tooltip carries the full name and key.
fn caption(act: &str) -> &'static str {
    match act {
        "add-url" => "URL",
        "create" => "Create",
        "remove" => "Remove",
        "start" => "Start",
        "pause" => "Pause",
        "stop" => "Stop",
        "queue-up" => "Up",
        "queue-down" => "Down",
        "alt-speed" => "Limits",
        "preferences" => "Settings",
        _ => "",
    }
}
