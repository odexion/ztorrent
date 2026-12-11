use crate::actions::{CustomizeLabel, DeleteLabel};
use crate::icons::bold_icon;
use crate::theme::{FONT_SIZE, NAV_ROW_H, Palette, RADIUS, TEXT_META, Theme};
use crate::workspace::{DraggedTorrents, Workspace};
use gpui::prelude::*;
use gpui::*;
use gpui_component::native_menu::NativeMenu;
use ztorrent_core::command::Command;
use ztorrent_core::{Category, tag_style};

impl Workspace {
    pub fn render_sidebar(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = Theme::get(cx).clone();
        let categories = [
            (
                Category::Downloading,
                "Downloading",
                "nav-downloading",
                p.ink,
            ),
            (Category::Seeding, "Seeding", "nav-seeding", p.ink),
            (Category::Completed, "Completed", "nav-completed", p.ink),
            (Category::Active, "Active", "nav-active", p.ink),
            (Category::Inactive, "Inactive", "nav-inactive", p.ink),
        ];

        let mut torrents = div().flex().flex_col().gap(px(1.)).child(self.tree_item(
            &p,
            Category::All,
            "Torrents",
            "torrents",
            p.ink_dim,
            true,
            false,
            cx,
        ));
        for (cat, label, ic, color) in categories {
            torrents = torrents.child(self.tree_item(&p, cat, label, ic, color, false, true, cx));
        }

        let mut labels = div().flex().flex_col().gap(px(1.)).child(
            div()
                .h(NAV_ROW_H)
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                // A heading, drawn like the Torrents row above it so the two
                // groups read as siblings.
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.ink)
                .child(bold_icon("nav-labels", 16., p.ink_dim))
                .child("Labels"),
        );
        for name in self.state.labels.clone() {
            let (symbol, color) = tag_style(self.state.label_styles.get(&name));
            let color = p.tag(color);
            labels = labels.child(self.tree_item(
                &p,
                Category::Label(name.clone()),
                &name,
                symbol,
                color,
                false,
                true,
                cx,
            ));
        }
        // Not a category, just an affordance -- quieter than the real labels.
        labels = labels.child(
            div()
                .id("new-label")
                .flex()
                .items_center()
                .gap(px(8.))
                .h(NAV_ROW_H)
                .pl(px(16.))
                .pr(px(10.))
                .rounded(RADIUS)
                .text_color(p.ink_faint)
                .hover(|s| s.bg(p.hover).text_color(p.ink))
                .child(bold_icon("create", 14., p.ink_faint))
                .child("New Label…")
                .on_click(cx.listener(|this, _, window, cx| this.new_label(None, window, cx)))
                .drag_over::<DraggedTorrents>({
                    let p = p.clone();
                    move |s, _, _, _| drop_target(s, &p)
                })
                .on_drop(cx.listener(|this, dragged: &DraggedTorrents, window, cx| {
                    this.new_label(Some(dragged.ids.clone()), window, cx)
                })),
        );
        // The app's own bucket, not a label anyone made: set off below the
        // user's labels so it doesn't read as one of them.
        labels = labels
            .child(div().h(px(1.)).mx(px(10.)).my(px(4.)).bg(p.line_soft))
            .child(self.tree_item(
                &p,
                Category::NoLabel,
                "No Label",
                "nav-nolabel",
                p.ink_dim,
                false,
                true,
                cx,
            ));

        // Settings is about the app, not the torrents: pinned under the
        // filters, apart from them, rather than in the toolbar of actions.
        let settings = div()
            .id("sidebar-settings")
            .flex()
            .items_center()
            .gap(px(8.))
            .h(NAV_ROW_H)
            .px(px(10.))
            .rounded(RADIUS)
            .text_color(p.ink_dim)
            .hover(|s| s.bg(p.hover).text_color(p.ink))
            .child(bold_icon("nav-settings", 16., p.ink_dim))
            .child("Settings")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::actions::Preferences), cx));

        div()
            .flex()
            .flex_col()
            .h_full()
            .bg(p.sidebar)
            .text_size(FONT_SIZE)
            .child(
                div()
                    .id("sidebar")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(16.))
                    .overflow_y_scroll()
                    .py(px(10.))
                    .px(px(8.))
                    .child(torrents)
                    .child(labels),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .py(px(6.))
                    .border_t_1()
                    .border_color(p.line_soft)
                    .child(settings),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn tree_item(
        &self,
        p: &Palette,
        cat: Category,
        label: &str,
        ic: &str,
        color: Hsla,
        root: bool,
        child: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.state.category == cat;
        let count = self.state.count(&cat);
        let id = SharedString::from(format!("cat-{cat:?}"));
        let is_label_target = matches!(cat, Category::NoLabel | Category::Label(_));
        let p2 = p.clone();
        let mut el = div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(NAV_ROW_H)
            .pl(px(if child { 16. } else { 10. }))
            .pr(px(10.))
            .rounded(RADIUS)
            .text_color(if cat == Category::NoLabel {
                p.ink_dim
            } else {
                p.ink
            })
            .when(selected || root, |d| d.font_weight(FontWeight::MEDIUM))
            // The chosen filter is filled with the accent, as Finder marks its sidebar.
            .when(selected, |d| d.bg(p.accent).text_color(gpui::white()))
            .when(!selected, |d| d.hover(|s| s.bg(p2.hover)))
            .child(bold_icon(
                ic,
                16.,
                if selected { gpui::white() } else { color },
            ))
            .child(div().flex_1().min_w_0().truncate().child(label.to_string()))
            .child(
                div()
                    .text_size(TEXT_META)
                    .text_color(if selected {
                        gpui::white().opacity(0.8)
                    } else {
                        p.ink_faint
                    })
                    .font_features(crate::theme::tabular())
                    .child(count.to_string()),
            )
            .on_click(cx.listener({
                let cat = cat.clone();
                move |this, _, _, cx| {
                    this.state.category = cat.clone();
                    this.filter_changed(cx);
                }
            }));
        if is_label_target {
            let p3 = p.clone();
            let target = match &cat {
                Category::Label(l) => l.clone(),
                _ => String::new(),
            };
            el = el
                .drag_over::<DraggedTorrents>(move |s, _, _, _| drop_target(s, &p3))
                .on_drop(cx.listener(move |this, dragged: &DraggedTorrents, _, cx| {
                    crate::bridge::send(
                        cx,
                        Command::SetLabel {
                            ids: dragged.ids.clone(),
                            label: target.clone(),
                        },
                    );
                    this.dragging = None;
                }));
        }
        if let Category::Label(name) = &cat {
            let name = name.clone();
            el = el.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                NativeMenu::new()
                    .menu(
                        format!("Customize \"{name}\"…"),
                        Box::new(CustomizeLabel { name: name.clone() }),
                    )
                    .separator()
                    .menu(
                        format!("Delete \"{name}\"…"),
                        Box::new(DeleteLabel { name: name.clone() }),
                    )
                    .show(ev.position, window, cx);
            });
        }
        el
    }
}

/// A label accepting a dropped torrent: an inset ring rather than a border, so
/// the row does not shift by a pixel as it lights up.
fn drop_target(s: StyleRefinement, p: &Palette) -> StyleRefinement {
    s.bg(p.accent_soft).border_2().border_color(p.accent)
}
