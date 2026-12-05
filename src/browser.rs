//! A game's content: its classes in a sidebar, the instances of the chosen one in a list, and the
//! selected one in full beside it.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use adanos_content::Codepage;
use adanos_content::Content;
use adanos_content::Files;
use adanos_content::Game;
use adanos_content::Kind;
use adanos_content::Value;
use gpui_kit::AnyElement;
use gpui_kit::AppContext as _;
use gpui_kit::Context;
use gpui_kit::ElementId;
use gpui_kit::Entity;
use gpui_kit::FocusHandle;
use gpui_kit::InteractiveElement as _;
use gpui_kit::IntoElement;
use gpui_kit::MouseButton;
use gpui_kit::ParentElement as _;
use gpui_kit::Render;
use gpui_kit::ScrollStrategy;
use gpui_kit::SharedString;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::Styled as _;
use gpui_kit::Subscription;
use gpui_kit::Task;
use gpui_kit::UniformListScrollHandle;
use gpui_kit::Window;
use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::Icon;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::h_flex;
use gpui_kit::component::h_resizable;
use gpui_kit::component::input::Input;
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::input::InputState;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable_panel;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::v_flex;
use gpui_kit::div;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::px;
use gpui_kit::uniform_list;

use crate::actions::*;
use crate::voice::Voices;

pub const ROW_HEIGHT: f32 = 28.;

pub struct Browser {
    pub game: Game,
    /// The mod the game was opened with, by its id.
    pub with_mod: Option<String>,
    /// The code page picked over the one found in the texts.
    pub codepage_choice: Option<Codepage>,
    /// The game's files as mounted, to find the dialogues' voices and the texts to translate in.
    pub(crate) files: Arc<Files>,
    pub(crate) content: Content,
    /// Classes in the order the sidebar shows them: items, NPCs and dialogues first.
    order: Vec<usize>,
    class: usize,
    rows: Rc<Vec<usize>>,
    pub(crate) selected: Option<usize>,
    search: Entity<InputState>,
    query: String,
    list_scroll: UniformListScrollHandle,
    back: Vec<usize>,
    forward: Vec<usize>,
    pub focus: FocusHandle,
    _voice: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Browser {
    pub fn new(
        game: Game,
        with_mod: Option<String>,
        codepage_choice: Option<Codepage>,
        files: Files,
        content: Content,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search names"));
        let subscription = cx.subscribe_in(&search, window, |this, state, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = state.read(cx).value().trim().to_owned();
                this.refresh(cx);
                this.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        });

        let featured = |kind: Kind| match kind {
            Kind::Item => 0,
            Kind::Npc => 1,
            Kind::Dialogue => 2,
            Kind::Other => 3,
        };
        let mut order: Vec<usize> = (0..content.classes.len()).collect();
        order.sort_by_key(|&i| {
            let class = &content.classes[i];
            (featured(class.kind), class.name.to_ascii_lowercase())
        });
        let class = order.first().copied().unwrap_or(0);

        let mut browser = Self {
            game,
            with_mod,
            codepage_choice,
            files: Arc::new(files),
            content,
            order,
            class,
            rows: Rc::default(),
            selected: None,
            search,
            query: String::new(),
            list_scroll: UniformListScrollHandle::new(),
            back: Vec::new(),
            forward: Vec::new(),
            focus: cx.focus_handle(),
            _voice: None,
            _subscriptions: vec![subscription],
        };
        browser.refresh(cx);
        browser.selected = browser.rows.first().copied();
        browser
    }

    pub fn content(&self) -> &Content {
        &self.content
    }

    /// What the window's title says: the game, and the mod if there is one.
    pub fn title(&self) -> String {
        match self.with_mod.as_deref().and_then(|id| self.game.find_mod(id)) {
            Some(m) => format!("{} — {}", m.title, self.game.name()),
            None => self.game.name(),
        }
    }

    /// Shows the texts in another code page, or the one found in them for `None`.
    pub fn set_codepage(&mut self, choice: Option<Codepage>, cx: &mut Context<Self>) {
        self.codepage_choice = choice;
        self.content.codepage = choice.unwrap_or(self.content.detected);
        self.refresh(cx);
    }

    /// Plays a spoken line's voice, or stops it if it is the one playing. It is decoded in the
    /// background; a long line takes a moment.
    pub(crate) fn toggle_voice(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if Voices::playing(cx) == Some(name.as_str()) {
            cx.global_mut::<Voices>().stop();
            cx.notify();
            return;
        }
        let data = match self.files.voice(&name) {
            Ok(Some(data)) => data.into_owned(),
            Ok(None) => return,
            Err(error) => {
                window.push_notification(Notification::error(error.report()), cx);
                return;
            }
        };
        let decoding = cx.background_spawn(async move {
            adanos_content::voice::decode(&data).map_err(|e| e.to_string())
        });
        self._voice = Some(cx.spawn_in(window, async move |this, cx| {
            let sound = decoding.await;
            let started = this.update_in(cx, |_, window, cx| {
                let played = sound.and_then(|sound| {
                    let duration = sound.duration();
                    let started = cx.global_mut::<Voices>().play(name.clone(), sound)?;
                    Ok((started, duration))
                });
                cx.notify();
                played
                    .inspect_err(|error| {
                        let note = Notification::error(format!("Cannot play {name}: {error}"));
                        window.push_notification(note, cx);
                    })
                    .ok()
            });
            let Ok(Some((started, duration))) = started else { return };
            // The device starts a little after the sound is handed over.
            cx.background_executor().timer(duration + Duration::from_millis(200)).await;
            let _ = this.update(cx, |_, cx| {
                cx.global_mut::<Voices>().ended(started);
                cx.notify();
            });
        }));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.content.classes.is_empty() {
            return;
        }
        self.rows = Rc::new(self.content.search(self.class, &self.query));
        cx.notify();
    }

    fn select_class(&mut self, class: usize, window: &mut Window, cx: &mut Context<Self>) {
        if class == self.class {
            return;
        }
        self.class = class;
        self.refresh(cx);
        self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        let first = self.rows.first().copied();
        if let Some(first) = first {
            self.select(first, true, cx);
        }
        window.focus(&self.focus, cx);
    }

    fn step_class(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.order.iter().position(|&c| c == self.class) else { return };
        let len = self.order.len() as isize;
        let next = self.order[(at as isize + delta).rem_euclid(len) as usize];
        self.select_class(next, window, cx);
    }

    /// Selects an entry of the current list, remembering the one before for going back.
    fn select(&mut self, entry: usize, remember: bool, cx: &mut Context<Self>) {
        if self.selected == Some(entry) {
            return;
        }
        if remember && let Some(previous) = self.selected {
            self.back.push(previous);
            self.forward.clear();
        }
        self.selected = Some(entry);
        cx.notify();
    }

    /// Shows any entry, switching to its class and clearing a search that hides it.
    pub(crate) fn navigate(&mut self, entry: usize, window: &mut Window, cx: &mut Context<Self>) {
        let class = self.content.entry(entry).class;
        if class != self.class {
            self.class = class;
            self.refresh(cx);
        }
        if !self.rows.contains(&entry) {
            self.search.update(cx, |search, cx| search.set_value("", window, cx));
            self.query.clear();
            self.refresh(cx);
        }
        self.select(entry, true, cx);
        self.reveal(entry);
    }

    fn reveal(&self, entry: usize) {
        if let Some(row) = self.rows.iter().position(|&e| e == entry) {
            self.list_scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
    }

    fn go_back(&mut self, _: &GoBack, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.back.pop() else { return };
        if let Some(current) = self.selected {
            self.forward.push(current);
        }
        self.show_from_history(entry, window, cx);
    }

    fn go_forward(&mut self, _: &GoForward, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.forward.pop() else { return };
        if let Some(current) = self.selected {
            self.back.push(current);
        }
        self.show_from_history(entry, window, cx);
    }

    fn show_from_history(&mut self, entry: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (back, forward) = (std::mem::take(&mut self.back), std::mem::take(&mut self.forward));
        self.navigate(entry, window, cx);
        self.back = back;
        self.forward = forward;
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let at = self.selected.and_then(|s| self.rows.iter().position(|&e| e == s));
        let last = self.rows.len() as isize - 1;
        let row = match at {
            Some(at) => (at as isize).saturating_add(delta).clamp(0, last),
            None if delta < 0 => last,
            None => 0,
        } as usize;
        let entry = self.rows[row];
        self.select(entry, false, cx);
        self.list_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
    }

    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| {
            search.focus(window, cx);
            search.select_all(window, cx);
        });
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut items = Vec::new();
        let mut others_started = false;
        for &class in &self.order {
            let info = &self.content.classes[class];
            if info.kind == Kind::Other && !others_started {
                others_started = true;
                items.push(
                    div()
                        .px_3()
                        .pt_3()
                        .pb_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Other classes")
                        .into_any_element(),
                );
            }
            let (icon, label) = match info.kind {
                Kind::Item => (IconName::Sword, "Items".to_owned()),
                Kind::Npc => (IconName::Users, "NPCs".to_owned()),
                Kind::Dialogue => (IconName::MessageSquareText, "Dialogues".to_owned()),
                Kind::Other => (IconName::Shapes, info.name.clone()),
            };
            let active = class == self.class;
            items.push(
                h_flex()
                    .id(("class", class))
                    .mx_1()
                    .px_2()
                    .h(px(30.))
                    .gap_2()
                    .rounded(theme.radius)
                    .text_sm()
                    .when(active, |this| {
                        this.bg(theme.sidebar_accent).text_color(theme.sidebar_accent_foreground)
                    })
                    .when(!active, |this| this.hover(|this| this.bg(theme.list_hover)))
                    .child(Icon::new(icon).small().text_color(if active {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(grouped(info.entries.len() as i64)),
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.select_class(class, window, cx)
                        }),
                    )
                    .into_any_element(),
            );
        }
        v_flex()
            .id("classes")
            .size_full()
            .py_2()
            .gap_0p5()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .children(items)
            .overflow_y_scrollbar()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let list = uniform_list(
            ("rows", self.class),
            self.rows.len(),
            cx.processor(|this, range: Range<usize>, window, cx| {
                range.map(|ix| this.render_row(ix, window, cx)).collect::<Vec<_>>()
            }),
        )
        .size_full()
        .track_scroll(&self.list_scroll);

        let empty = self.rows.is_empty().then(|| {
            v_flex()
                .absolute()
                .inset_0()
                .items_center()
                .justify_center()
                .gap_1()
                .child(Icon::new(IconName::Search).large().text_color(theme.muted_foreground))
                .child(div().text_sm().child(format!("Nothing matches “{}”", self.query)))
        });

        v_flex()
            .size_full()
            .child(
                h_flex().p_2().border_b_1().border_color(theme.border).child(
                    Input::new(&self.search)
                        .small()
                        .prefix(
                            Icon::new(IconName::Search).small().text_color(theme.muted_foreground),
                        )
                        .cleanable(true),
                ),
            )
            .child(
                div()
                    .id("list-body")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .children(empty)
                    .vertical_scrollbar(&self.list_scroll),
            )
    }

    fn render_row(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let entry_ix = self.rows[ix];
        let entry = self.content.entry(entry_ix);
        let selected = self.selected == Some(entry_ix);
        let focused = self.focus.contains_focused(window, cx);
        let label = self.content.label(entry_ix);
        let note = self.row_note(entry_ix);
        let row_bg = if selected {
            if focused { theme.list_active } else { theme.list_active.opacity(0.6) }
        } else if ix % 2 == 1 {
            theme.list_even
        } else {
            theme.transparent
        };
        h_flex()
            .id(ElementId::Name(SharedString::from(entry.name.clone())))
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_3()
            .gap_3()
            .text_sm()
            .bg(row_bg)
            .when(!selected, |this| this.hover(|this| this.bg(theme.list_hover)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(label),
            )
            .children(note.map(|note| {
                div()
                    .flex_none()
                    .max_w(px(220.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(note)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.select(entry_ix, true, cx);
                }),
            )
            .into_any_element()
    }

    /// What a row says on its right: an item's value, an NPC's level, a dialogue's NPC, or the
    /// instance's name in the scripts when its title is shown.
    fn row_note(&self, entry: usize) -> Option<String> {
        let content = &self.content;
        let e = content.entry(entry);
        let int = |name: &str| match e.members.iter().find(|m| m.name == name)?.values.first()? {
            Value::Int(v) => Some(*v),
            _ => None,
        };
        let note = match e.kind {
            Kind::Item => {
                int("VALUE").filter(|&v| v != 0).map(|v| format!("{} gold", grouped(v.into())))
            }
            Kind::Npc => int("LEVEL").filter(|&v| v != 0).map(|v| format!("level {v}")),
            Kind::Dialogue => e
                .dialogue
                .as_ref()
                .and_then(|d| d.npc)
                .and_then(|npc| content.by_symbol(npc))
                .map(|npc| content.label(npc)),
            Kind::Other => None,
        };
        let titled = !e.title.trim().is_empty();
        match note {
            Some(note) => Some(note),
            None if titled => Some(e.name.clone()),
            None => None,
        }
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let content = &self.content;
        let count = self.rows.len();
        let total = content.classes.get(self.class).map_or(0, |c| c.entries.len());
        let left = if self.query.is_empty() {
            format!("{} instances", grouped(total as i64))
        } else {
            format!("{} of {} match", grouped(count as i64), grouped(total as i64))
        };
        let mut right = vec![format!("Texts: {}", content.codepage)];
        right.push(
            if content.scripts_in_archive {
                "Scripts from an archive"
            } else {
                "Scripts from the folder"
            }
            .to_owned(),
        );
        if !content.has_library {
            right.push("No dialogue texts".into());
        }
        h_flex()
            .h(px(26.))
            .px_3()
            .gap_3()
            .justify_between()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.status_bar)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(left)
            .child(right.join(" · "))
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .h(px(36.))
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("back")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .disabled(self.back.is_empty())
                    .tooltip_with_action("Back", &GoBack, Some(BROWSER))
                    .on_click(cx.listener(|this, _, window, cx| this.go_back(&GoBack, window, cx))),
            )
            .child(
                Button::new("forward")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowRight)
                    .disabled(self.forward.is_empty())
                    .tooltip_with_action("Forward", &GoForward, Some(BROWSER))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.go_forward(&GoForward, window, cx)),
                    ),
            )
            .child(div().pl_2().text_sm().text_color(theme.muted_foreground).child(
                self.content.classes.get(self.class).map_or(String::new(), |c| match c.kind {
                    Kind::Item => "Items".to_owned(),
                    Kind::Npc => "NPCs".to_owned(),
                    Kind::Dialogue => "Dialogues".to_owned(),
                    Kind::Other => c.name.clone(),
                }),
            ))
    }
}

impl Render for Browser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .id("browser")
            .key_context(BROWSER)
            .track_focus(&self.focus)
            .size_full()
            .bg(theme.background)
            .on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::go_forward))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.step(isize::MIN / 2, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.step(isize::MAX / 2, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.step(20, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.step(-20, cx)))
            .on_action(
                cx.listener(|this, _: &NextClass, window, cx| this.step_class(1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousClass, window, cx| this.step_class(-1, window, cx)),
            )
            .child(self.render_toolbar(cx))
            .child(
                h_resizable("browser-split")
                    .child(
                        resizable_panel()
                            .size(px(220.))
                            .size_range(px(150.)..px(400.))
                            .child(self.render_sidebar(cx)),
                    )
                    .child(
                        resizable_panel()
                            .size(px(420.))
                            .size_range(px(260.)..px(900.))
                            .child(self.render_list(cx)),
                    )
                    .child(resizable_panel().child(self.render_detail(cx))),
            )
            .child(self.render_status(cx))
    }
}

/// A number with its thousands apart, like `12 614`.
pub fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202F}');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_thousands() {
        assert_eq!(grouped(5), "5");
        assert_eq!(grouped(12614), "12\u{202F}614");
        assert_eq!(grouped(-1_000_000), "-1\u{202F}000\u{202F}000");
        assert_eq!(grouped(100), "100");
    }
}
